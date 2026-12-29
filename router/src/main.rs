//! SwiftRoute: a small PCB router with no UI. It reads a board exported from KiCad, routes it on a grid,
//! and writes text: a state to resume from, routes for KiCad, metrics, and when it is stuck an
//! `ask.md` for an agent, who answers with hints and resumes it. Only routing that the checker
//! (`../../check`) accepts is reported clean.
//!
//! Exit status: 0 done, every net routed and the verdict clean; 3 paused, read ask.md; 4 done but
//! some nets are not routed (the rest is clean); 2 the checker refused the routing; 1 an error.

mod ask;
mod board;
mod couple;
mod desk;
mod dsn;
mod elec;
mod escape;
mod export;
mod extra;
mod grid;
mod hints;
mod ohms;
mod plot;
mod route;
mod state;
mod text;
mod tune;
mod verify;

/// The manual, inside the program: it always matches the version that prints it.
const DOCS: [(&str, &str, &str); 10] = [
    ("overview", "how it works, what it was tested on, and where everything is", include_str!("../../docs/OVERVIEW.md")),
    ("guide", "the best result on a real board, step by step", include_str!("../../docs/GUIDE.md")),
    ("desk", "look at a routed board and edit it: pictures and bulk edits", include_str!("../../docs/DESK.md")),
    ("pause", "steer the router with hints when it stops and asks; candidates", include_str!("../../docs/PAUSE.md")),
    ("commands", "every command, option and exit status", include_str!("../../docs/COMMANDS.md")),
    ("dsn", "boards from other PCB programs", include_str!("../../docs/DSN.md")),
    ("extra", "currents, noise, holes and layer stack: how to fill in the form", include_str!("../../docs/EXTRA.md")),
    ("electrical", "the electrical spec and scores", include_str!("../../docs/ELECTRICAL.md")),
    ("formats", "every file format and hint", include_str!("../../docs/FORMATS.md")),
    ("trouble", "when something goes wrong", include_str!("../../docs/TROUBLESHOOTING.md")),
];

use hints::Hints;
use route::{Params, Router};
use std::time::Instant;

const HELP: &str = "SwiftRoute: a small PCB router for agents, with a separate checker.

  swiftroute route BOARD.wb [--out DIR] [--hints FILE] [--pause stuck|always|never] [--set KEY=N]...
                   [--time S]      stop after about S seconds with the best there is; the stages share the time
                   [--pitch MM]    another grid than the board file's
                   [--tries N]     N seeds at once on N threads; keeps the best
                   [--again N]     while nets are left open, up to N more runs, on another seed or grid
                                   (default 3); not with --tries, a pause, or hints that name places
                   A Specctra BOARD.dsn works too, with import's options; DIR then also gets routes.ses
  swiftroute resume STATE.ws [--out DIR] [--hints FILE] [--pause ...] [--set KEY=N]...
  swiftroute candidates BOARD.wb|STATE.ws [--out DIR] [--tries N] [--keep K] [--hints FILE]
  swiftroute check STATE.ws              the checker's verdict, recomputed
  swiftroute show STATE.ws [--layer L] [--box i0,j0 i1,j1] [--net NET]
  swiftroute export STATE.ws             routes for KiCad, to standard output
  swiftroute metrics STATE.ws            lengths, vias, couplings, to standard output

Any PCB program that writes Specctra DSN and reads SES (docs/DSN.md):
  swiftroute import BOARD.dsn [BOARD.wb] [--keep pours|all|none] [--edge MM] [--pitch MM] [--hole-clearance MM]
              [--copper-to-hole MM] [--neck MM]
              [--route-planes [--plane-only LAYER]...] [--trust-zones all|planes] [--thermal pth|none]
              [--guard-pours auto|none] [--extra FILE]
  swiftroute extra BOARD.dsn [OUT.json]      a form for what DSN can't say: currents, noise, holes, layer
              stack, equal lengths. Fill it in (docs/EXTRA.md) and give it back with --extra
  swiftroute ses BOARD.wb ROUTES.wr [OUT.ses]      after changing routes with `swiftroute edit`

  swiftroute ohms BOARD.wb 50 90/0.15    track widths for 50 ohm, and for a 90 ohm pair 0.15 mm apart, per layer;
              0.2@LAYER and 0.2/0.15@LAYER ask what a width gives. Reads the board from stdin for -

  swiftroute docs [PAGE]                 the manual: guide, desk, pause, commands, ...
  swiftroute --version

Writes into DIR (default `out`): state.ws, routes.wr, metrics.txt, report.txt, and ask.md
when it pauses. Exit 0 done; 3 paused (read DIR/ask.md, write hints, resume); 4 done with
nets left unrouted; 2 the checker refused; 1 error.

For agents, on BOARD.wb and ROUTES.wr alone (docs/DESK.md):
  swiftroute look BOARD.wb ROUTES.wr [--net N] [--box X0,Y0,X1,Y1] [--png F] [--list]
  swiftroute edit BOARD.wb ROUTES.wr EDITS|- [--dry] [--rivals [--threads N]]
  swiftroute verify BOARD.wb ROUTES.wr

Settings for --set: seed via_cost wrong_dir pres pres_growth hist_step iters stall noise_cost room_cost rip_rounds rip_victims incremental local_iters via_trim trim_hist trim_wrong shake shake_victims shake_work pair.
";

const DONE: i32 = 0;
const ERROR: i32 = 1;
const REFUSED: i32 = 2;
const PAUSED: i32 = 3;
const PARTIAL: i32 = 4;

#[derive(Clone, Copy, PartialEq)]
enum Pause {
    Stuck,
    Always,
    Never,
}

struct Options {
    words: Vec<String>,
    out: String,
    hints: Option<String>,
    pause: Pause,
    sets: Vec<(String, u64)>,
    tries: u32,
    /// How many more runs to make while nets are left open.
    again: usize,
    /// The pitch was asked for: stay on it.
    own_pitch: bool,
    /// Another pitch than the board file's.
    pitch: Option<u64>,
    /// Seconds that `route` may take.
    time: Option<u64>,
    keep: usize,
    layer: Option<String>,
    boxed: Option<(String, String)>,
    net: Option<String>,
}

fn options(args: &Vec<String>) -> Result<Options, String> {
    let mut o = Options {
        words: Vec::new(),
        out: String::from("out"),
        hints: None,
        pause: Pause::Stuck,
        sets: Vec::new(),
        tries: 0,
        again: 3,
        own_pitch: false,
        pitch: None,
        time: None,
        keep: 3,
        layer: None,
        boxed: None,
        net: None,
    };
    let mut k = 1;
    while k < args.len() {
        let a = args[k].as_bytes();
        let next = |k: usize| -> Result<String, String> {
            if k + 1 < args.len() { Ok(args[k + 1].clone()) } else { Err(format!("{} needs a value", args[k])) }
        };
        if text::is(a, "--out") {
            o.out = next(k)?;
            k += 2;
        } else if text::is(a, "--hints") {
            o.hints = Some(next(k)?);
            k += 2;
        } else if text::is(a, "--pause") {
            let v = next(k)?;
            o.pause = if text::same(&v, "always") {
                Pause::Always
            } else if text::same(&v, "never") {
                Pause::Never
            } else {
                Pause::Stuck
            };
            k += 2;
        } else if text::is(a, "--set") {
            let v = next(k)?;
            let b = v.as_bytes();
            let mut eq = 0;
            while eq < b.len() && b[eq] != b'=' {
                eq += 1;
            }
            if eq == b.len() {
                return Err(String::from("--set wants KEY=N"));
            }
            o.sets.push((text::string(&b[..eq]), text::nat(&b[eq + 1..])?));
            check_sets(&o.sets)?;
            k += 2;
        } else if text::is(a, "--tries") {
            o.tries = text::nat(next(k)?.as_bytes())? as u32;
            k += 2;
        } else if text::is(a, "--again") {
            o.again = text::nat(next(k)?.as_bytes())? as usize;
            k += 2;
        } else if text::is(a, "--time") {
            o.time = Some(text::nat(next(k)?.as_bytes())?.clamp(1, 1_000_000));
            k += 2;
        } else if text::is(a, "--pitch") {
            let p = text::parse_mm(next(k)?.as_bytes())?;
            if p < 10_000 || p % 2 != 0 {
                return Err(String::from("--pitch wants millimetres, such as 0.1"));
            }
            (o.pitch, o.own_pitch) = (Some(p as u64), true);
            k += 2;
        } else if text::is(a, "--keep") {
            o.keep = text::nat(next(k)?.as_bytes())? as usize;
            k += 2;
        } else if text::is(a, "--layer") {
            o.layer = Some(next(k)?);
            k += 2;
        } else if text::is(a, "--net") {
            o.net = Some(next(k)?);
            k += 2;
        } else if text::is(a, "--box") {
            let a1 = next(k)?;
            let a2 = next(k + 1)?;
            o.boxed = Some((a1, a2));
            k += 3;
        } else {
            o.words.push(args[k].clone());
            k += 1;
        }
    }
    Ok(o)
}

impl Options {
    /// When the time asked for with `--time` is over, less a little to check and write the result.
    fn end(&self) -> Option<Instant> {
        self.time.map(|t| Instant::now() + std::time::Duration::from_millis(t * 950))
    }
}

fn ends_with(s: &str, tail: &str) -> bool {
    let a = s.as_bytes();
    let b = tail.as_bytes();
    a.len() >= b.len() && &a[a.len() - b.len()..] == b
}

fn path(dir: &str, name: &str) -> String {
    format!("{}/{}", dir, name)
}

fn make_dir(dir: &str) -> Result<(), String> {
    match std::fs::create_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(_) => Err(format!("cannot create `{}`", dir)),
    }
}

/// A fresh router from a board, with hints from a file applied.
fn fresh(board_path: &str, hints_path: &Option<String>, sets: &Vec<(String, u64)>, pitch: Option<u64>) -> Result<Router, String> {
    let mut b = board::load(board_path)?;
    if let Some(p) = pitch {
        b.regrid(p);
        b.own_grid = true;
    }
    let g = grid::Grid::new(&b);
    let mut h = Hints::new();
    if let Some(hp) = hints_path {
        let bytes = text::read(hp)?;
        hints::add(&mut h, &b, &g, &bytes, true);
    }
    let mut p = Params::default();
    let mut all = Vec::new();
    for (k, v) in &h.sets {
        all.push((k.clone(), *v));
    }
    for (k, v) in sets {
        all.push((k.clone(), *v));
    }
    apply_sets(&mut p, &all);
    Ok(start(b, p, h))
}

fn start(b: board::Board, p: Params, h: Hints) -> Router {
    let mut r = Router::new(b, p, h);
    state::apply_wire_hints(&mut r);
    let mut n = 1;
    while n < r.nets.len() {
        if !r.nets[n].locked.is_empty() {
            r.add_claims(n);
        }
        n += 1;
    }
    r
}

/// Some nets can't get through at the width of their class, as between the switches of a keyboard. Those that
/// can at the board's narrowest get that width, on a finer grid if it takes one, and the run starts over. A
/// report line if any did.
fn narrow(r: &mut Router, p: &Params) -> Option<String> {
    let plain = r.b.clone();
    let mut b = plain.clone();
    let before = (r.snapshot(), std::mem::take(&mut r.hist), r.iter, r.best, r.since_best);
    let (now, until) = (r.p.pres, r.until);
    let nets: Vec<(usize, u32)> = r.squeezed().into_iter().filter(|n| b.narrow(*n)).map(|n| (n, r.count_parts(n))).collect();
    if nets.is_empty() {
        r.hist = before.1;
        return None;
    }
    // Hints name cells of this grid.
    let mut pitches = if plain.own_grid || !r.hints.kept.is_empty() { Vec::new() } else { b.other_pitches() };
    pitches.retain(|q| *q < plain.pitch);
    pitches.sort_unstable_by(|p, q| q.cmp(p));
    // Half the pitch comes first: it keeps the lines that the board's grid was laid on.
    let half = plain.pitch / 2;
    if !plain.own_grid && r.hints.kept.is_empty() && half % 2 == 0 && b.fine_enough(half) {
        pitches.insert(0, half);
    }
    // A few nets are not worth a grid on which every round takes long.
    let few = nets.len() * 30 < r.nets.len();
    pitches.retain(|q| b.cells(*q) <= if few { HUGE / 2 } else { HUGE });
    pitches.insert(0, plain.pitch);
    let board = |r: &mut Router, pitch: u64, nets: &mut dyn Iterator<Item = usize>| {
        let mut b = plain.clone();
        nets.for_each(|n| { b.narrow(n); });
        if pitch != b.pitch {
            b.regrid(pitch);
        }
        let h = std::mem::replace(&mut r.hints, Hints::new());
        r.shrink();
        *r = start(b, p.clone(), h);
    };
    let mut best = (plain.pitch, Vec::new());
    for pitch in pitches {
        board(r, pitch, &mut nets.iter().map(|x| x.0));
        let good: Vec<usize> = nets.iter().filter(|(n, parts)| r.count_parts(*n) < *parts).map(|x| x.0).collect();
        if good.len() > best.1.len() {
            best = (pitch, good);
        }
        if best.1.len() == nets.len() {
            break;
        }
    }
    let (pitch, good) = best;
    if good.len() < nets.len() {
        board(r, pitch, &mut good.iter().copied());
        // Known already: no need to ask again.
        nets.iter().for_each(|(n, _)| { r.count_parts(*n); });
    }
    if good.is_empty() {
        // The same board as before: its first round still holds.
        r.restore(before.0);
        (r.hist, r.iter, r.best, r.since_best) = (before.1, before.2, before.3, before.4);
        (r.p.pres, r.until) = (now, until);
        return None;
    }
    let names: Vec<&str> = good.iter().map(|n| r.b.nets[*n].name.as_str()).collect();
    let grid = if pitch == plain.pitch { String::new() } else { format!(", on a grid of {} mm", text::mm(pitch as i64)) };
    Some(format!("narrowed {} nets to {} mm, the board's narrowest{}, since they can't get through at their class's width: {}", good.len(), text::mm(r.b.neck as i64), grid, names.join(" ")))
}

/// The keys `--set` takes, as `apply_sets` reads them.
const SET_KEYS: [&str; 23] = [
    "seed", "via_cost", "wrong_dir", "pres", "pres_growth", "hist_step", "iters", "max_iters", "stall", "stall_limit", "noise_cost", "room_cost",
    "rip_rounds", "rip_victims", "incremental", "local_iters", "via_trim", "trim_hist", "trim_wrong", "shake", "shake_victims", "shake_work", "pair",
];

fn check_sets(sets: &Vec<(String, u64)>) -> Result<(), String> {
    for (k, _) in sets {
        let mut known = false;
        for &name in &SET_KEYS {
            if text::same(k, name) {
                known = true;
            }
        }
        if !known {
            return Err(format!("--set: unknown setting `{}` (known: {})", k, SET_KEYS.join(" ")));
        }
    }
    Ok(())
}

fn apply_sets(p: &mut Params, sets: &Vec<(String, u64)>) {
    for (k, v) in sets {
        let v = *v;
        if text::same(k, "seed") {
            p.seed = v;
        } else if text::same(k, "via_cost") {
            p.via_cost = v;
        } else if text::same(k, "wrong_dir") {
            p.wrong_dir = v;
        } else if text::same(k, "pres") {
            p.pres = v;
        } else if text::same(k, "pres_growth") {
            p.pres_growth = v;
        } else if text::same(k, "hist_step") {
            p.hist_step = v as u32;
        } else if text::same(k, "iters") || text::same(k, "max_iters") {
            p.max_iters = v as u32;
        } else if text::same(k, "stall") || text::same(k, "stall_limit") {
            p.stall_limit = v as u32;
        } else if text::same(k, "noise_cost") {
            p.noise_cost = v;
        } else if text::same(k, "room_cost") {
            p.room_cost = v;
        } else if text::same(k, "rip_rounds") {
            p.rip_rounds = v as u32;
        } else if text::same(k, "rip_victims") {
            p.rip_victims = v as u32;
        } else if text::same(k, "incremental") {
            p.incremental = v as u32;
        } else if text::same(k, "local_iters") {
            p.local_iters = v as u32;
        } else if text::same(k, "via_trim") {
            p.via_trim = v;
        } else if text::same(k, "trim_hist") {
            p.trim_hist = v as u32;
        } else if text::same(k, "trim_wrong") {
            p.trim_wrong = v;
        } else if text::same(k, "shake") {
            p.shake = v as u32;
        } else if text::same(k, "shake_victims") {
            p.shake_victims = v as u32;
        } else if text::same(k, "shake_work") {
            p.shake_work = v;
        } else if text::same(k, "pair") {
            p.pair = v;
        }
    }
}

fn load(o: &Options) -> Result<Router, String> {
    if o.words.len() < 2 {
        return Err(String::from("missing the state file"));
    }
    let extra = match &o.hints {
        Some(hp) => Some(text::read(hp)?),
        None => None,
    };
    state::load(&o.words[1], extra.as_ref(), &o.sets)
}

struct Outcome {
    code: i32,
    verdict: verify::Verdict,
    report: Vec<String>,
    /// What is left open lies on separate boards: no hint, seed or grid can join it.
    hopeless: bool,
}

/// Adds the time since `clock` to `times` under `name`, and restarts the clock.
fn lap(clock: &mut Instant, times: &mut Vec<(String, u64)>, name: &str) {
    let t = clock.elapsed().as_millis() as u64;
    times.push((String::from(name), t));
    *clock = Instant::now();
}

/// Negotiates, legalises, has the checker judge the result, and tunes lengths. Returns early with
/// PAUSED when negotiation stalls and an agent should look.
/// `early` gets the board once it is routed, before the passes that only make it better.
/// With an `end`, each stage gets a share of the time until then.
fn run(r: &mut Router, pause: Pause, problems: &mut Vec<usize>, why: &mut String, early: &dyn Fn(&Router, &Vec<String>), end: Option<Instant>) -> Outcome {
    let begin = Instant::now();
    let stage = |percent: u32| end.map(|e| begin + e.saturating_duration_since(begin) * percent / 100);
    let mut order = r.order();
    let budget = r.iter + r.p.max_iters;
    let mut report = Vec::new();
    let mut clock = Instant::now();
    let iter0 = r.iter;
    if !r.hints.finish {
        r.since_best = 0;
        r.best = usize::MAX;
        // PathFinder need not end at its best iteration: keep the one with the fewest nets
        // clashing, and legalise from that.
        let mut snap = None;
        let mut snap_bad = usize::MAX;
        let mut snap_iter = 0;
        let mut last_bad = usize::MAX;
        let first_iter = r.iter;
        let before = r.p.clone();
        let mut asked = false;
        loop {
            r.until = stage(45);
            if r.iter >= budget || r.iter > 0 && r.late() {
                break;
            }
            let mut bad = r.iterate(&order);
            if !asked && r.b.neck > 0 && !r.squeezed().is_empty() {
                asked = true;
                if let Some(line) = narrow(r, &before) {
                    report.push(line);
                }
                // It started over: what was learned belongs to another grid.
                if r.iter == 0 {
                    order = r.order();
                    r.best = usize::MAX;
                    r.until = stage(45);
                    (snap, snap_bad, snap_iter) = (None, usize::MAX, 0);
                    bad = r.iterate(&order);
                }
            }
            last_bad = bad.len();
            if bad.len() < snap_bad && !bad.is_empty() {
                snap_bad = bad.len();
                snap_iter = r.iter;
                snap = Some(r.snapshot());
            }
            if bad.is_empty() {
                snap = None;
                break;
            }
            if r.since_best >= r.p.stall_limit {
                if pause != Pause::Never {
                    *problems = bad;
                    *why = format!(
                        "negotiation stalled: {} nets still clash after {} iterations without progress",
                        problems.len(),
                        r.p.stall_limit
                    );
                    return Outcome { code: PAUSED, verdict: r.verdict(), report, hopeless: false };
                }
                break;
            }
        }
        if let Some(sn) = snap {
            if last_bad > snap_bad {
                r.restore(sn);
                report.push(format!(
                    "negotiated {} iterations; went back to iteration {}, with {} nets clashing (the last had {})",
                    r.iter - first_iter, snap_iter - first_iter, snap_bad, last_bad
                ));
            } else {
                report.push(format!("negotiated {} iterations; {} nets still clashed", r.iter - first_iter, last_bad));
            }
        } else if last_bad == 0 {
            report.push(format!("negotiated {} iterations; no net clashes", r.iter - first_iter));
        }
    }
    let mut times: Vec<(String, u64)> = Vec::new();
    lap(&mut clock, &mut times, "negotiate");
    let mut cut = r.legalize(&order);
    report.append(&mut cut);
    lap(&mut clock, &mut times, "legalise");
    r.until = stage(60);
    let mut fixed = r.repair(&order);
    report.append(&mut fixed);
    lap(&mut clock, &mut times, "repair");
    r.until = stage(80);
    let mut ripped = r.rip_repair(&order, r.p.rip_rounds, r.p.rip_victims as usize);
    report.append(&mut ripped);
    lap(&mut clock, &mut times, "rip-up");
    let mut pruned = r.prune(&order);
    report.append(&mut pruned);
    r.until = stage(85);
    let mut trimmed = r.trim_vias(&order, r.p.via_trim, 3);
    report.append(&mut trimmed);
    lap(&mut clock, &mut times, "trim");
    let mut paired = r.pair_up(&order, 2, 6);
    report.append(&mut paired);
    lap(&mut clock, &mut times, "pair");
    early(r, &report);
    r.until = stage(95);
    let mut shaken = r.shake(&order, r.p.via_trim, r.p.shake, r.p.shake_victims as usize);
    report.append(&mut shaken);
    let mut pruned = r.prune(&order);
    report.append(&mut pruned);
    lap(&mut clock, &mut times, "shake");
    let mut groups = r.match_lengths();
    report.append(&mut groups);
    let mut evened = r.match_pairs();
    report.append(&mut evened);
    // The checker decides. If it refuses, give up the nets it names and ask again.
    lap(&mut clock, &mut times, "tune");
    let mut more = r.add_vias(&order);
    let mut grown = r.widen(&order);
    let mut verdict = r.verdict();
    if !verdict.clean && !grown.is_empty() {
        // Growth must never cost a net: without it, does the board pass?
        for n in r.nets.iter_mut() {
            n.wide = Vec::new();
        }
        grown = vec![String::from("widening undone: the checker refused it")];
        verdict = r.verdict();
    }
    report.append(&mut more);
    report.append(&mut grown);
    lap(&mut clock, &mut times, "widen");
    let mut rounds = 0;
    while !verdict.clean && rounds < 50 {
        rounds += 1;
        let pairs = r.offenders();
        let mut victims = Vec::new();
        for &(a, b) in &pairs {
            let ra = r.b.class_of(a).priority as u64 + r.hints.boost(a);
            let victim = if b != 0 && (b as usize) < r.nets.len() && r.nets[b as usize].status == route::ROUTED && r.nets[b as usize].locked.is_empty() {
                let rb = r.b.class_of(b).priority as u64 + r.hints.boost(b);
                if rb < ra { b } else { a }
            } else {
                a
            };
            let mut seen = false;
            for &v in &victims {
                if v == victim {
                    seen = true;
                }
            }
            if !seen {
                victims.push(victim);
            }
            let partner = if b == 0 { String::from("a keepout, a hole or the board edge") } else { r.b.nets[b as usize].name.clone() };
            report.push(format!("checker refused {} near {}", r.b.nets[a as usize].name, partner));
        }
        if victims.is_empty() {
            break;
        }
        for &v in &victims {
            let v = v as usize;
            r.remove_claims(v);
            r.nets[v].wires = Vec::new();
            r.nets[v].locked = Vec::new();
            r.nets[v].status = route::FAILED;
            r.nets[v].why = String::from("the checker refused its copper");
        }
        verdict = r.verdict();
    }
    lap(&mut clock, &mut times, "check");
    let mut total = 0u64;
    for (_, t) in &times {
        total += *t;
    }
    let iters = (r.iter - iter0) as u64;
    for (name, t) in &times {
        let each = if name == "negotiate" && iters > 0 { format!(" ({} iterations, {} ms each)", iters, *t / iters) } else { String::new() };
        report.push(format!("time {} {} ms{}", name, t, each));
    }
    report.push(format!("time total {} ms", total));
    if !verdict.clean {
        return Outcome { code: REFUSED, verdict, report, hopeless: false };
    }
    let mut left = Vec::new();
    let mut n = 1;
    while n < r.nets.len() {
        let s = r.nets[n].status;
        let wanted = s != route::SINGLE && s != route::SKIPPED;
        if wanted && (s != route::ROUTED || !verdict.connected[n]) {
            left.push(n);
        }
        n += 1;
    }
    // Hints can't help a net whose pads lie on separate boards.
    let hopeless = left.iter().all(|n| r.parts[*n] == route::Parts::Boards && r.joins_all(*n));
    if !left.is_empty() && !hopeless && pause != Pause::Never && !r.hints.finish {
        *problems = left;
        *why = String::from("some nets could not be routed; the rest is clean. Help with hints, or `finish` to accept");
        return Outcome { code: PAUSED, verdict, report, hopeless };
    }
    if pause == Pause::Always && !r.hints.finish {
        *problems = left.clone();
        *why = String::from("review requested (--pause always). Resume with `finish` in the hints to accept");
        return Outcome { code: PAUSED, verdict, report, hopeless };
    }
    let code = if left.is_empty() { DONE } else { PARTIAL };
    Outcome { code, verdict, report, hopeless }
}

fn verdict_line(r: &Router, v: &verify::Verdict) -> String {
    let mut wanted = 0;
    let mut connected = 0;
    let mut n = 1;
    while n < r.nets.len() {
        let s = r.nets[n].status;
        if s != route::SINGLE && s != route::SKIPPED {
            wanted += 1;
            if v.connected[n] {
                connected += 1;
            }
        }
        n += 1;
    }
    let mut s = format!(
        "clearance {} connected {} of {} roots {} items {}",
        if v.clean { "clean" } else { "REFUSED" },
        connected,
        wanted,
        if v.roots_ok { "ok" } else { "bad" },
        v.items
    );
    if v.fanned > 0 {
        s.push_str(&format!(" (of which {} by vias to their zone, whose fill makes the rest)", v.fanned));
    }
    s
}

fn write_outputs(r: &Router, out: &Outcome, dir: &str, problems: &Vec<usize>, why: &str) -> Result<(), String> {
    make_dir(dir)?;
    let st = path(dir, "state.ws");
    let vl = verdict_line(r, &out.verdict);
    state::save(r, &st, &vl)?;
    text::write(&path(dir, "routes.wr"), &r.export())?;
    if dsn::has_map(&r.b.path) {
        dsn::session(&r.b.path, &path(dir, "routes.wr"), &path(dir, "routes.ses"))?;
    }
    text::write(&path(dir, "metrics.txt"), &r.metrics())?;
    let mut rep = String::new();
    rep.push_str(&format!("verdict {}\n", vl));
    rep.push_str(&format!("summary {}\n", r.summary_line()));
    let mut n = 1;
    while n < r.nets.len() {
        let s = r.nets[n].status;
        if s != route::ROUTED && s != route::SINGLE {
            rep.push_str(&format!("net {} {} {}\n", r.b.nets[n].name, route::status_name(s), r.nets[n].why));
        } else if s == route::ROUTED && r.is_fanout(n) {
            let fans = r.fan_terms(n).len();
            rep.push_str(&format!("net {} fanned out: {} pads with a via to its zone{}{}\n", r.b.nets[n].name,
                fans, if r.nets[n].why.is_empty() { String::new() } else { format!("; {}", r.nets[n].why) },
                if out.verdict.connected[n] { "" } else { " (not all reach a via)" }));
        } else if s == route::ROUTED && !r.joins_all(n) {
            rep.push_str(&format!("net {} partial {}\n", r.b.nets[n].name, r.nets[n].why));
        } else if s == route::ROUTED && !out.verdict.connected[n] && r.parts[n] == route::Parts::Boards {
            rep.push_str(&format!("net {} apart: its pads lie on parts of the board that no track can join; each part is routed by itself\n", r.b.nets[n].name));
        } else if s == route::ROUTED && !out.verdict.connected[n] && r.parts[n] == route::Parts::Pocket {
            rep.push_str(&format!("net {} partial fixed copper or an edge boxes in some of its pads; the rest is routed\n", r.b.nets[n].name));
        } else if s == route::ROUTED && !out.verdict.connected[n] {
            rep.push_str(&format!("net {} routed but NOT connected per the checker\n", r.b.nets[n].name));
        }
        n += 1;
    }
    for line in &out.report {
        rep.push_str(&format!("{}\n", line));
    }
    text::write(&path(dir, "report.txt"), &rep)?;
    let ask_path = path(dir, "ask.md");
    if out.code == PAUSED {
        text::write(&ask_path, &r.ask(why, problems, &st, dir))?;
    } else {
        let _ = std::fs::remove_file(&ask_path);
    }
    Ok(())
}

fn finish(r: &mut Router, o: &Options) -> Result<i32, String> {
    let mut problems = Vec::new();
    let mut why = String::new();
    let out = run(r, o.pause, &mut problems, &mut why, &|_, _| {}, o.end());
    conclude(r, out, &problems, &why, o)
}

/// Whether a file of hints may point at cells of the grid.
fn names_cells(hints: &Option<String>) -> Result<bool, String> {
    let free = ["prefer", "vias", "first", "skip", "set"];
    match hints {
        Some(h) => Ok(text::lines(&text::read(h)?).iter().any(|l| !free.iter().any(|w| text::is(&l.words[0], w)))),
        None => Ok(false),
    }
}

/// How many connections a run may lack for another seed to be the better bet than another grid.
const NEAR: u64 = 3;

/// Grid cells from which on `route` prefers a coarser grid.
const HUGE: u64 = 6_000_000;

/// Routes a board, and as long as nets are left open tries it again, `--again` times at most. A run that
/// lacks a few connections was unlucky: another seed often finds the way. One that lacks more may be on
/// the wrong grid: how tracks fit between fine pins depends on where it lies. Keeps the best run. A
/// pause leaves the next step to the agent instead, and hints that name cells mean this grid's cells.
fn route_again(o: &Options) -> Result<i32, String> {
    // A run that is stopped from outside must not come to nothing: what is routed is on disk before the
    // passes that polish it.
    let save = |r: &Router, report: &Vec<String>| {
        let verdict = r.verdict();
        if verdict.clean {
            let mut report = report.clone();
            report.push(String::from("written before the last passes: this run was stopped, or is still going"));
            let _ = write_outputs(r, &Outcome { code: PARTIAL, verdict, report, hopeless: false }, &o.out, &Vec::new(), "");
        }
    };
    let (begin, end) = (Instant::now(), o.end());
    let attempt = |pitch: Option<u64>, more: u64, first: bool| -> Result<(Router, Outcome, Vec<usize>, String), String> {
        let mut r = fresh(&o.words[1], &o.hints, &o.sets, pitch)?;
        // On a huge grid a round takes so long that few fit in. Pins off a coarser one get their own ways out,
        // so start there; the finer ones stay for later runs.
        if first && pitch.is_none() && r.b.cells(r.b.pitch) > HUGE && !names_cells(&o.hints)? {
            if let Some(p) = r.b.other_pitches().into_iter().max().filter(|p| *p * 2 >= r.b.pitch * 3) {
                r = fresh(&o.words[1], &o.hints, &o.sets, Some(p))?;
                r.b.own_grid = false;
            }
        }
        r.p.seed += more;
        r.b.own_grid = r.b.own_grid || o.own_pitch;
        let mut problems = Vec::new();
        let mut why = String::new();
        let out = if first {
            run(&mut r, o.pause, &mut problems, &mut why, &save, end)
        } else {
            run(&mut r, o.pause, &mut problems, &mut why, &|_, _| {}, end)
        };
        Ok((r, out, problems, why))
    };
    let mut best = attempt(o.pitch, 0, true)?;
    let took = begin.elapsed();
    if best.1.code == PARTIAL && o.again > 0 && !best.1.hopeless && !names_cells(&o.hints)? {
        let line = |x: &(Router, Outcome, Vec<usize>, String)| {
            let s = score(&x.0, &x.1);
            format!("grid {} mm, seed {}: {} connections open, in {} nets, {} vias{}", text::mm(x.0.b.pitch as i64), x.0.p.seed, s.1, s.2, s.3, if s.0 != 0 { ", refused by the checker" } else { "" })
        };
        let mut lines = vec![line(&best)];
        let mut grids = if o.own_pitch { Vec::new() } else { best.0.b.other_pitches() };
        // A seed that was asked for stays.
        let mut seeds = if o.sets.iter().any(|s| text::same(&s.0, "seed")) { 0 } else { o.again as u64 };
        let mut more = 0;
        for _ in 0..o.again {
            // Another run is worth it only if it gets about as long as the first.
            if end.is_some_and(|e| e.saturating_duration_since(Instant::now()) < took * 3 / 4) {
                break;
            }
            let near = score(&best.0, &best.1).1 <= NEAR;
            let (pitch, seed) = if seeds > 0 && (near || grids.is_empty()) {
                seeds -= 1;
                more += 1;
                (best.0.b.pitch, more)
            } else if !grids.is_empty() {
                (grids.remove(0), 0)
            } else {
                break;
            };
            // On disk first: a run that is stopped must not cost the result there is.
            write_outputs(&best.0, &best.1, &o.out, &best.2, &best.3)?;
            best.0.shrink();
            let next = attempt(Some(pitch), seed, false)?;
            lines.push(line(&next));
            if score(&next.0, &next.1) < score(&best.0, &best.1) {
                best = next;
            }
            if best.1.code == DONE {
                break;
            }
        }
        lines.iter().for_each(|l| println!("{}", l));
        lines.append(&mut best.1.report);
        best.1.report = lines;
    }
    let (mut r, out, problems, why) = best;
    conclude(&mut r, out, &problems, &why, o)
}

/// How good a finished run is, smaller better: refused last, then connections still to make, nets with
/// any, vias, length.
fn score(r: &Router, out: &Outcome) -> (u64, u64, u64, u64, u64) {
    let mut unrouted = 0;
    let mut pads = 0;
    let mut vias = 0;
    let mut length = 0;
    let mut n = 1;
    while n < r.nets.len() {
        let s = r.nets[n].status;
        if s != route::SINGLE && s != route::SKIPPED && (s != route::ROUTED || !out.verdict.connected[n]) {
            unrouted += 1;
            let all = r.nets[n].terms.len() as u64;
            pads += if s == route::ROUTED { r.missing(n).max(1) } else { all.saturating_sub(1) };
        }
        let len = r.length(n);
        length += len.total;
        vias += len.vias as u64;
        n += 1;
    }
    (if out.verdict.clean { 0 } else { 1 }, pads, unrouted, vias, length)
}

/// `route --tries N`: routes with N seeds on N threads, one router each, and keeps the best.
fn route_tries(o: &Options) -> Result<i32, String> {
    let mut base = 1;
    for (k, v) in &o.sets {
        if text::same(k, "seed") {
            base = *v;
        }
    }
    let mut handles = Vec::new();
    let mut k = 0;
    while k < o.tries {
        let path = o.words[1].clone();
        let hints = o.hints.clone();
        let mut sets = o.sets.clone();
        sets.push((String::from("seed"), base + k as u64));
        let (pause, pitch, end) = (o.pause, o.pitch, o.end());
        handles.push(std::thread::spawn(move || -> Result<(Router, Outcome, Vec<usize>, String), String> {
            let mut r = fresh(&path, &hints, &sets, pitch)?;
            let mut problems = Vec::new();
            let mut why = String::new();
            let out = run(&mut r, pause, &mut problems, &mut why, &|_, _| {}, end);
            Ok((r, out, problems, why))
        }));
        k += 1;
    }
    let mut best: Option<(Router, Outcome, Vec<usize>, String)> = None;
    let mut best_score = (0, 0, 0, 0, 0);
    let mut lines = Vec::new();
    let mut k = 0;
    for h in handles {
        let got = match h.join() {
            Ok(x) => x?,
            Err(_) => return Err(String::from("a routing thread panicked")),
        };
        let sc = score(&got.0, &got.1);
        lines.push(format!(
            "try {} seed {}: {} connections open, in {} nets, {} vias{}",
            k + 1,
            base + k as u64,
            sc.1,
            sc.2,
            sc.3,
            if sc.0 != 0 { ", refused by the checker" } else { "" }
        ));
        let better = match &best {
            None => true,
            Some(_) => sc < best_score,
        };
        if better {
            best_score = sc;
            best = Some(got);
        }
        k += 1;
    }
    let (mut r, mut out, problems, why) = match best {
        Some(b) => b,
        None => return Err(String::from("--tries needs at least 1")),
    };
    for l in &lines {
        println!("{}", l);
    }
    lines.push(format!("kept seed {} of {} tries", r.p.seed, o.tries));
    let mut head = lines;
    head.append(&mut out.report);
    out.report = head;
    conclude(&mut r, out, &problems, &why, o)
}

/// Writes a finished run's outputs and prints its outcome.
fn conclude(r: &mut Router, out: Outcome, problems: &Vec<usize>, why: &str, o: &Options) -> Result<i32, String> {
    write_outputs(r, &out, &o.out, problems, why)?;
    println!("{}", verdict_line(r, &out.verdict));
    println!("{}", r.summary_line());
    match out.code {
        DONE => println!("done: every net routed; outputs in {}/", o.out),
        PAUSED => println!("paused: read {}/ask.md, write hints, then `swiftroute resume {}/state.ws --hints FILE`", o.out, o.out),
        PARTIAL => println!("done with nets unrouted: see {}/report.txt", o.out),
        _ => println!("the checker refused the routing: see {}/report.txt", o.out),
    }
    Ok(out.code)
}

// ---- Candidates

struct Candidate {
    label: String,
    unrouted: u64,
    length: u64,
    vias: u64,
    crosstalk: u64,
    cells: Vec<u32>,
    state: Router,
    code: i32,
    verdict: String,
}

fn dominates(a: &Candidate, b: &Candidate) -> bool {
    let le = a.unrouted <= b.unrouted && a.length <= b.length && a.vias <= b.vias && a.crosstalk <= b.crosstalk;
    let lt = a.unrouted < b.unrouted || a.length < b.length || a.vias < b.vias || a.crosstalk < b.crosstalk;
    le && lt
}

/// 1 - |A ∩ B| / |A ∪ B| over sorted cell lists, in thousandths.
fn distance(a: &Vec<u32>, b: &Vec<u32>) -> u64 {
    let (mut i, mut j, mut both) = (0, 0, 0u64);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            both += 1;
            i += 1;
            j += 1;
        } else if a[i] < b[j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let union = a.len() as u64 + b.len() as u64 - both;
    if union == 0 { 0 } else { 1000 - both * 1000 / union }
}

fn candidates(o: &Options) -> Result<i32, String> {
    if o.words.len() < 2 {
        return Err(String::from("candidates needs a board or a state"));
    }
    let src = o.words[1].clone();
    make_dir(&o.out)?;
    // Variants: (seed, via cost, direction mode). Each changes the order or the costs.
    let variants: [(u64, u64, u8); 8] = [(1, 800, 0), (7, 800, 0), (1, 300, 0), (1, 2000, 0), (1, 800, 1), (13, 800, 2), (29, 500, 0), (41, 1200, 1)];
    let mut all: Vec<Candidate> = Vec::new();
    let mut t = 0;
    let tries = if o.tries == 0 { 6 } else { o.tries };
    while t < tries as usize && t < variants.len() {
        let (seed, via, dir) = variants[t];
        let mut sets = o.sets.clone();
        sets.push((String::from("seed"), seed));
        sets.push((String::from("via_cost"), via));
        let mut r = if ends_with(&src, ".ws") {
            let extra = match &o.hints {
                Some(hp) => Some(text::read(hp)?),
                None => None,
            };
            let mut r = state::load(&src, extra.as_ref(), &sets)?;
            // A branch keeps the parent's locked wires and hints, but routes the rest afresh.
            let mut n = 1;
            while n < r.nets.len() {
                if r.nets[n].status == route::ROUTED || r.nets[n].status == route::FAILED {
                    r.rip(n);
                    r.nets[n].status = route::OPEN;
                }
                n += 1;
            }
            r.iter = 0;
            r
        } else {
            fresh(&src, &o.hints, &sets, None)?
        };
        r.p.dir_mode = dir;
        let mut problems = Vec::new();
        let mut why = String::new();
        let out = run(&mut r, Pause::Never, &mut problems, &mut why, &|_, _| {}, None);
        let mut unrouted = 0;
        let mut n = 1;
        while n < r.nets.len() {
            let s = r.nets[n].status;
            if s != route::SINGLE && s != route::SKIPPED && (s != route::ROUTED || !out.verdict.connected[n]) {
                unrouted += 1;
            }
            n += 1;
        }
        let mut length = 0;
        let mut vias = 0;
        let mut cells = Vec::new();
        let mut n = 1;
        while n < r.nets.len() {
            let len = r.length(n);
            length += len.total;
            vias += len.vias as u64;
            let mut c = r.touched(n);
            cells.append(&mut c);
            n += 1;
        }
        cells.sort_unstable_by_key(|c| *c);
        let label = format!("seed {} via_cost {} dirs {}", seed, via, ["kept", "swapped", "ignored"][dir as usize]);
        let verdict = verdict_line(&r, &out.verdict);
        println!("try {}: {} -> {} unrouted, {}, {}", t + 1, label, unrouted, r.summary_line(), verdict);
        let crosstalk = r.crosstalk();
        if out.verdict.clean {
            all.push(Candidate { label, unrouted, length, vias, crosstalk, cells, state: r, code: out.code, verdict });
        }
        t += 1;
    }
    // Keep the Pareto front, then at most `keep` of it, chosen to differ: start from the best and
    // add the one farthest (by shared cells) from those kept.
    let mut front = Vec::new();
    let mut a = 0;
    while a < all.len() {
        let mut beaten = false;
        let mut b = 0;
        while b < all.len() {
            if b != a && dominates(&all[b], &all[a]) {
                beaten = true;
            }
            // Of two equal candidates keep the first.
            if b < a && all[b].unrouted == all[a].unrouted && all[b].length == all[a].length && all[b].vias == all[a].vias && all[b].crosstalk == all[a].crosstalk {
                beaten = true;
            }
            b += 1;
        }
        if !beaten {
            front.push(a);
        }
        a += 1;
    }
    let mut chosen: Vec<usize> = Vec::new();
    if !front.is_empty() {
        let mut best = front[0];
        for &f in &front {
            let x = &all[f];
            let y = &all[best];
            if (x.unrouted, x.length) < (y.unrouted, y.length) {
                best = f;
            }
        }
        chosen.push(best);
        while chosen.len() < o.keep && chosen.len() < front.len() {
            let mut pick = usize::MAX;
            let mut far = 0;
            for &f in &front {
                let mut taken = false;
                for &c in &chosen {
                    if c == f {
                        taken = true;
                    }
                }
                if taken {
                    continue;
                }
                let mut near = u64::MAX;
                for &c in &chosen {
                    let d = distance(&all[f].cells, &all[c].cells);
                    if d < near {
                        near = d;
                    }
                }
                if pick == usize::MAX || near > far {
                    pick = f;
                    far = near;
                }
            }
            // Candidates that share almost all their copper are not worth a SPICE run each.
            if pick == usize::MAX || far < 50 {
                break;
            }
            chosen.push(pick);
        }
    }
    let mut md = String::from("# SwiftRoute candidates\n\n");
    md.push_str(&format!("From `{}`: {} tries, {} clean, {} on the Pareto front (unrouted, length, vias, crosstalk), {} kept.\n\n", src, tries, all.len(), front.len(), chosen.len()));
    md.push_str("| name | variant | unrouted | length mm | vias | noisy-quiet coupling mm | verdict |\n|---|---|---|---|---|---|---|\n");
    let mut k = 0;
    while k < chosen.len() {
        let c = &all[chosen[k]];
        let name = format!("cand-{}", k + 1);
        let dir = path(&o.out, &name);
        make_dir(&dir)?;
        let out = Outcome { code: c.code, verdict: c.state.verdict(), report: Vec::new(), hopeless: false };
        write_outputs(&c.state, &out, &dir, &Vec::new(), "")?;
        md.push_str(&format!("| {} | {} | {} | {} | {} | {} | {} |\n", name, c.label, c.unrouted, text::mm(c.length as i64), c.vias, text::mm(c.crosstalk as i64), c.verdict));
        k += 1;
    }
    md.push_str("\nEach `cand-N/` holds state.ws, routes.wr, metrics.txt and report.txt. Branch from one with\n`swiftroute resume cand-N/state.ws --hints FILE`, or `swiftroute candidates cand-N/state.ws` to vary it again.\n");
    text::write(&path(&o.out, "candidates.md"), &md)?;
    println!("kept {} candidates; see {}/candidates.md", chosen.len(), o.out);
    Ok(if chosen.is_empty() { PARTIAL } else { DONE })
}

fn show(o: &Options) -> Result<i32, String> {
    let r = load(o)?;
    let layer = match &o.layer {
        Some(l) => match r.b.layer_by_name(l.as_bytes()) {
            Some(l) => l,
            None => return Err(format!("unknown layer `{}`", l)),
        },
        None => 0,
    };
    let focus = match &o.net {
        Some(n) => match r.b.net_by_name(n.as_bytes()) {
            Some(n) => n,
            None => return Err(format!("unknown net `{}`", n)),
        },
        None => 0,
    };
    let (i0, j0, i1, j1) = match &o.boxed {
        Some((a, b)) => {
            let p = text::tuple(a.as_bytes())?;
            let q = text::tuple(b.as_bytes())?;
            if p.len() != 2 || q.len() != 2 || p[0] < 0 || p[1] < 0 || q[0] < 0 || q[1] < 0 {
                return Err(String::from("--box wants i0,j0 i1,j1"));
            }
            (p[0] as usize, p[1] as usize, q[0] as usize, q[1] as usize)
        }
        None => {
            if focus != 0 {
                r.region(focus as usize, 6)
            } else {
                (0, 0, r.g.nx - 1, r.g.ny - 1)
            }
        }
    };
    let m = r.map(layer, grid::min(i0, i1), grid::min(j0, j1), grid::max(i0, i1), grid::max(j0, j1), focus);
    println!("layer {} ({}); {}", layer, r.b.layers[layer].name, r.legend_text(&m.legend));
    print!("{}", m.text);
    println!("{}", ask::LEGEND);
    Ok(DONE)
}

fn main_inner(args: Vec<String>) -> Result<i32, String> {
    if let Some(done) = desk::main(&args) {
        return done;
    }
    if args.get(1).is_some_and(|a| a == "--version" || a == "-V") {
        println!("swiftroute {}", env!("CARGO_PKG_VERSION"));
        return Ok(DONE);
    }
    // Import's options come out first: `--keep` means something else to `candidates`.
    let mut args = args;
    let mut from = dsn::Options::new();
    let design = args.get(2).is_some_and(|a| ends_with(a, ".dsn") || ends_with(a, ".DSN"));
    if design {
        let mut k = 3;
        while k < args.len() {
            let n = from.take(&args, k)?;
            if n == 0 {
                k += 1;
            } else {
                args.drain(k..k + n);
            }
        }
    }
    let mut o = options(&args)?;
    if o.words.is_empty() || text::same(&o.words[0], "help") {
        print!("{}", HELP);
        return Ok(DONE);
    }
    let cmd = o.words[0].clone();
    if text::same(&cmd, "docs") {
        let Some(name) = o.words.get(1) else {
            for (name, about, _) in DOCS {
                println!("swiftroute docs {:<11} {}", name, about);
            }
            return Ok(DONE);
        };
        let Some(d) = DOCS.iter().find(|d| text::same(d.0, name)) else {
            return Err(format!("no page `{}`; `swiftroute docs` lists them", name));
        };
        print!("{}", d.2);
        return Ok(DONE);
    }
    if text::same(&cmd, "ohms") {
        if o.words.len() < 3 {
            return Err(String::from("ohms needs a board and what to work out: swiftroute ohms BOARD.wb 50 90/0.15"));
        }
        let text = if o.words[1] == "-" {
            std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?
        } else {
            std::fs::read_to_string(&o.words[1]).map_err(|e| format!("cannot read `{}`: {}", o.words[1], e))?
        };
        let s = ohms::Stack::read(&text)?;
        for q in &o.words[2..] {
            print!("{}", s.answer(q)?);
        }
        return Ok(DONE);
    }
    if text::same(&cmd, "extra") {
        if !design {
            return Err(String::from("extra needs a Specctra .dsn file"));
        }
        let to = match o.words.get(2) {
            Some(t) => t.clone(),
            None => format!("{}.extra.json", &o.words[1][..o.words[1].len() - 4]),
        };
        if std::path::Path::new(&to).exists() {
            return Err(format!("`{}` is there already; name another file to write an empty form", to));
        }
        from.form = Some(to);
        print!("{}", dsn::import(&o.words[1], "", &from)?);
        Ok(DONE)
    } else if text::same(&cmd, "import") {
        if !design {
            return Err(String::from("import needs a Specctra .dsn file"));
        }
        let to = match o.words.get(2) {
            Some(t) => t.clone(),
            None => format!("{}.wb", &o.words[1][..o.words[1].len() - 4]),
        };
        print!("{}", dsn::import(&o.words[1], &to, &from)?);
        Ok(DONE)
    } else if text::same(&cmd, "ses") {
        if o.words.len() < 3 {
            return Err(String::from("ses needs a board and its routes: swiftroute ses BOARD.wb ROUTES.wr [OUT.ses]"));
        }
        let to = match o.words.get(3) {
            Some(t) => t.clone(),
            None => format!("{}.ses", o.words[2].strip_suffix(".wr").unwrap_or(&o.words[2])),
        };
        println!("{}", dsn::session(&o.words[1], &o.words[2], &to)?);
        Ok(DONE)
    } else if text::same(&cmd, "route") {
        if o.words.len() < 2 {
            return Err(String::from("route needs a board file"));
        }
        if let Some(w) = o.words.iter().find(|w| w.starts_with("--")) {
            return Err(format!("route has no option `{}`; see `swiftroute help`", w));
        }
        if design {
            make_dir(&o.out)?;
            let to = path(&o.out, "board.wb");
            print!("{}", dsn::import(&o.words[1], &to, &from)?);
            o.words[1] = to;
            o.own_pitch |= from.pitch.is_some();
        }
        if o.tries > 1 {
            return route_tries(&o);
        }
        route_again(&o)
    } else if text::same(&cmd, "resume") {
        let mut r = load(&o)?;
        finish(&mut r, &o)
    } else if text::same(&cmd, "candidates") {
        candidates(&o)
    } else if text::same(&cmd, "check") {
        let r = load(&o)?;
        let v = r.verdict();
        println!("{}", verdict_line(&r, &v));
        let mut n = 1;
        while n < r.nets.len() {
            let s = r.nets[n].status;
            if s != route::SINGLE && s != route::SKIPPED && !v.connected[n] {
                println!("unconnected {} ({})", r.b.nets[n].name, route::status_name(s));
                for (x, y, layers) in r.unreached(n) {
                    println!("  pad not reached: ({}, {}) mm, layers {}", text::mm(x), text::mm(y), layers);
                }
            }
            n += 1;
        }
        Ok(if v.clean { DONE } else { REFUSED })
    } else if text::same(&cmd, "show") {
        show(&o)
    } else if text::same(&cmd, "export") {
        let r = load(&o)?;
        print!("{}", r.export());
        Ok(DONE)
    } else if text::same(&cmd, "metrics") {
        let r = load(&o)?;
        print!("{}", r.metrics());
        Ok(DONE)
    } else {
        Err(format!("unknown command `{}`; try `swiftroute help`", cmd))
    }
}

fn main() {
    let mut args = Vec::new();
    for a in std::env::args() {
        args.push(a);
    }
    let code = match main_inner(args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("swiftroute: {}", e);
            ERROR
        }
    };
    std::process::exit(code);
}
