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
    let mut b = String::from("wend-board 1\narea 0 0 30000000 16000000\npitch 100000\ngrid 0 0\nhole_clearance 250000\nlayer F.Cu h\nlayer B.Cu v\n\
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
