//! The program from outside: it routes the example board, its own check agrees, and copper that
//! breaks a clearance is refused.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn swiftroute(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_swiftroute")).current_dir(dir).args(args).output().unwrap()
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

/// A fresh folder with the example board, routed into `r/`.
fn routed(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/tiny.wb"), dir.join("tiny.wb")).unwrap();
    let o = swiftroute(&dir, &["route", "tiny.wb", "--out", "r"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("clearance clean connected 4 of 4 roots ok"), "{}", text(&o));
    dir
}

#[test]
fn routes_the_example_and_checks_it() {
    let dir = routed("route");
    assert_eq!(swiftroute(&dir, &["check", "r/state.ws"]).status.code(), Some(0));
    let o = swiftroute(&dir, &["verify", "tiny.wb", "r/routes.wr"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

#[test]
fn routes_the_same_way_every_time() {
    let (a, b) = (routed("same1"), routed("same2"));
    assert_eq!(std::fs::read(a.join("r/routes.wr")).unwrap(), std::fs::read(b.join("r/routes.wr")).unwrap());
}

#[test]
fn refuses_a_track_across_other_nets() {
    let dir = routed("refuse");
    let before = std::fs::read(dir.join("r/routes.wr")).unwrap();
    std::fs::write(dir.join("edits.txt"), "wire SIG 105,51 F 105,56\n").unwrap();
    let o = swiftroute(&dir, &["edit", "tiny.wb", "r/routes.wr", "edits.txt"]);
    assert_eq!(o.status.code(), Some(4), "{}", text(&o));
    assert!(text(&o).contains("NO"), "{}", text(&o));
    assert_eq!(std::fs::read(dir.join("r/routes.wr")).unwrap(), before, "a refused edit must change nothing");
}

#[test]
fn a_broken_clearance_is_not_clean() {
    let dir = routed("broken");
    // The same copper on a board that asks for more clearance than it has.
    let board = std::fs::read_to_string(dir.join("tiny.wb")).unwrap();
    let strict = board.replace("class USB width 200000 clearance 150000", "class USB width 200000 clearance 900000");
    assert_ne!(board, strict);
    std::fs::write(dir.join("strict.wb"), strict).unwrap();
    let o = swiftroute(&dir, &["verify", "strict.wb", "r/routes.wr"]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(text(&o).contains("NOT CLEAN"), "{}", text(&o));
}

/// A pair between two chips 24 mm apart, with a row of pads of other nets in the way: it must come out side by
/// side, of about equal length, and without a clash.
#[test]
fn a_pair_runs_side_by_side() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pair");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut b = String::from("swiftroute-board 1\narea 0 0 30000000 16000000\npitch 100000\ngrid 0 0\nhole_clearance 250000\nlayer F.Cu h\nlayer B.Cu v\n\
        class Default width 200000 clearance 150000 via 600000 300000 gap 200000 priority 0\n\
        net 1 D+ Default\nnet 2 D- Default\nnet 3 A Default\nnet 4 B Default\npair D+ D-\n");
    // Net, x, y: the pair's pads change places at the far end.
    for (net, x, y) in [(1, 3_000_000, 8_000_000), (1, 27_000_000, 8_900_000), (2, 3_000_000, 8_900_000), (2, 27_000_000, 8_000_000),
        (3, 15_000_000, 7_000_000), (3, 15_000_000, 10_000_000), (4, 10_000_000, 3_000_000), (4, 20_000_000, 13_000_000)] {
        b += &format!("pad {net} 1 {x} {y} 300000 200000 0 150000\n");
    }
    std::fs::write(dir.join("pair.wb"), &b).unwrap();
    let run = |out: &str, more: &[&str]| {
        let o = swiftroute(&dir, &[&["route", "pair.wb", "--out", out, "--pause", "never"], more].concat());
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        assert_eq!(swiftroute(&dir, &["verify", "pair.wb", &format!("{out}/routes.wr")]).status.code(), Some(0));
        std::fs::read_to_string(dir.join(out).join("report.txt")).unwrap() + &std::fs::read_to_string(dir.join(out).join("metrics.txt")).unwrap()
    };
    let r = run("on", &[]);
    let after = |s: &str, key: &str| -> u64 { s.split(key).nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap() };
    assert!(after(&r, "pair D+ / D-: ") >= 80, "{r}");
    assert!(after(&r, "pair D+ D- skew ") <= 250_000, "{r}");
    assert!(!run("off", &["--set", "pair=0"]).contains("side by side"));
}

/// Files that say `wend-`, the project's first name, still work.
#[test]
fn reads_files_with_the_old_name() {
    let dir = routed("old");
    for f in ["tiny.wb", "r/routes.wr", "r/state.ws"] {
        let s = std::fs::read_to_string(dir.join(f)).unwrap();
        assert!(s.contains("swiftroute-"), "{}", f);
        std::fs::write(dir.join(f), s.replace("swiftroute-", "wend-")).unwrap();
    }
    assert_eq!(swiftroute(&dir, &["verify", "tiny.wb", "r/routes.wr"]).status.code(), Some(0));
    assert_eq!(swiftroute(&dir, &["check", "r/state.ws"]).status.code(), Some(0));
}

/// What `ask.md` tells an agent to run is a command that exists.
#[test]
fn a_pause_names_a_command_that_works() {
    let dir = routed("ask");
    let o = swiftroute(&dir, &["route", "tiny.wb", "--out", "p", "--pause", "always"]);
    assert_eq!(o.status.code(), Some(3), "{}", text(&o));
    let ask = std::fs::read_to_string(dir.join("p/ask.md")).unwrap();
    let line = ask.lines().find(|l| l.contains(" resume ")).unwrap();
    std::fs::write(dir.join("h.txt"), "finish\n").unwrap();
    let args: Vec<&str> = line.split_whitespace().skip(1).map(|w| if w == "HINTS" { "h.txt" } else { w }).collect();
    assert!(line.starts_with("swiftroute "), "{}", line);
    assert_eq!(swiftroute(&dir, &args).status.code(), Some(0));
}

#[test]
fn prints_its_version_and_its_manual() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    assert!(text(&swiftroute(dir, &["--version"])).starts_with("swiftroute 0."));
    let list = text(&swiftroute(dir, &["docs"]));
    for l in list.lines() {
        let page = l.split_whitespace().nth(2).unwrap();
        assert!(text(&swiftroute(dir, &["docs", page])).starts_with("# "), "{}", page);
    }
    assert_eq!(swiftroute(dir, &["docs", "nothing"]).status.code(), Some(1));
}

/// Two boards in one file: each half of a net is routed, the link that can't exist is reported open, and
/// no time goes into trying it on other seeds and grids.
#[test]
fn a_net_on_two_boards_is_routed_on_each() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("halves");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut b = String::from("swiftroute-board 1\narea 0 0 30000000 10000000\npitch 100000\ngrid 0 0\nhole_clearance 250000\nlayer F.Cu h\nlayer B.Cu v\n\
        class Default width 200000 clearance 150000 via 600000 300000 gap 200000 priority 0\nnet 1 GND Default\nnet 2 A Default\n");
    for (net, x, y) in [(1, 2, 2), (1, 10, 8), (1, 6, 5), (1, 20, 2), (1, 28, 8), (1, 24, 5), (2, 4, 8), (2, 11, 2)] {
        b += &format!("pad {net} 1 {}000000 {}000000 300000 200000 0 150000\n", x, y);
    }
    b += "keepout 3 15000000 5000000 1000000 5000000 novia\n";
    std::fs::write(dir.join("b.wb"), &b).unwrap();
    let o = swiftroute(&dir, &["route", "b.wb", "--out", "r"]);
    assert_eq!(o.status.code(), Some(4), "{}", text(&o));
    let r = std::fs::read_to_string(dir.join("r/report.txt")).unwrap();
    assert!(r.contains("connected 1 of 2") && r.contains("net GND apart") && !r.contains("seed 2"), "{r}");
    let look = text(&swiftroute(&dir, &["look", "b.wb", "r/routes.wr"]));
    assert_eq!(look.matches(" -> ").count(), 1, "{look}");
}

/// A slot that only the board's narrowest track fits through: the net that must pass gets that width, and
/// only that net. With the slot off the grid, it takes a finer grid as well.
#[test]
fn a_net_narrows_to_get_through_a_slot() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("slot");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, middle) in [("on", 5_000_000), ("off", 5_100_000)] {
        let mut b = String::from("swiftroute-board 1\narea 0 0 30000000 10000000\npitch 200000\ngrid 0 0\nhole_clearance 250000\n#neck 150000\nlayer F.Cu h\nlayer B.Cu v\n\
            class Default width 250000 clearance 150000 via 600000 300000 gap 200000 priority 0\nnet 1 A Default\nnet 2 B Default\n");
        for (net, x, y) in [(1, 2, 2), (1, 28, 8), (2, 4, 8), (2, 11, 2)] {
            b += &format!("pad {net} 1 {x}000000 {y}000000 300000 200000 0 150000\n");
        }
        // Two walls with 0.5 mm between them: 0.15 mm and its clearances fit, 0.25 mm not.
        for (y, h) in [((middle - 250_000) / 2, (middle - 250_000) / 2), ((middle + 250_000 + 10_000_000) / 2, (10_000_000 - middle - 250_000) / 2)] {
            b += &format!("keepout 3 15000000 {y} 300000 {h}\n");
        }
        std::fs::write(dir.join("b.wb"), &b).unwrap();
        let o = swiftroute(&dir, &["route", "b.wb", "--out", name, "--pause", "never"]);
        let r = std::fs::read_to_string(dir.join(name).join("report.txt")).unwrap();
        assert_eq!(o.status.code(), Some(0), "{name} {r}");
        assert!(r.contains("narrowed 1 nets to 0.150 mm") && r.contains("on a grid of") == (name == "off"), "{r}");
        let copper = std::fs::read_to_string(dir.join(name).join("routes.wr")).unwrap();
        let widths = |net: &str| -> Vec<String> { copper.lines().filter(|l| l.starts_with(&format!("seg {net} "))).map(|l| l.split(' ').next_back().unwrap().to_string()).collect() };
        assert!(widths("1").iter().all(|w| w == "150000") && widths("2").iter().all(|w| w == "250000"), "{copper}");
        assert_eq!(swiftroute(&dir, &["check", &format!("{name}/state.ws")]).status.code(), Some(0));
        // Not a net whose current asks for its width.
        std::fs::write(dir.join("amps.wb"), format!("{b}want A 250000 250000\n")).unwrap();
        assert_ne!(swiftroute(&dir, &["route", "amps.wb", "--out", "amps", "--pause", "never"]).status.code(), Some(0));
        assert!(!std::fs::read_to_string(dir.join("amps/report.txt")).unwrap().contains("narrowed"));
        assert_eq!(swiftroute(&dir, &["resume", &format!("{name}/state.ws"), "--out", "again", "--pause", "never"]).status.code(), Some(0));
    }
}

/// `--time` ends a run in time, with a checked result; what `route` doesn't know, it refuses.
#[test]
fn stops_in_time_and_refuses_unknown_options() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("time");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // More nets across than the middle has room for: without a limit it tries for long.
    let mut b = String::from("swiftroute-board 1\narea 0 0 40000000 40000000\npitch 200000\ngrid 0 0\nhole_clearance 250000\nlayer F.Cu h\nlayer B.Cu v\n\
        class Default width 250000 clearance 150000 via 600000 300000 gap 200000 priority 0\nkeepout 3 20000000 10000000 300000 9000000\nkeepout 3 20000000 31500000 300000 8500000\n");
    for n in 1..=60 {
        b += &format!("net {n} N{n} Default\n");
    }
    for n in 1..=60u64 {
        b += &format!("pad {n} 1 {} {}000000 300000 200000 0 150000\n", 2_000_000 + n % 4 * 2_000_000, 4 + n / 2);
        b += &format!("pad {n} 1 {} {}000000 300000 200000 0 150000\n", 38_000_000 - n % 4 * 2_000_000, 34 - n / 2);
    }
    std::fs::write(dir.join("b.wb"), b).unwrap();
    let begin = std::time::Instant::now();
    let o = swiftroute(&dir, &["route", "b.wb", "--out", "o", "--pause", "never", "--time", "2"]);
    assert!(begin.elapsed().as_secs() < 10, "{:?}", begin.elapsed());
    assert_eq!(o.status.code(), Some(4), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(swiftroute(&dir, &["check", "o/state.ws"]).status.code(), Some(0));
    let o = swiftroute(&dir, &["route", "b.wb", "--tme", "2"]);
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("--tme"));
}
