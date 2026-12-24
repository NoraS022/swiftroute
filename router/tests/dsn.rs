//! Specctra files from outside: `examples/tiny.dsn` in, routed, a session out.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn swiftroute(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_swiftroute")).current_dir(dir).args(args).output().unwrap()
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

fn example() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/tiny.dsn")).unwrap()
}

fn folder(name: &str, dsn: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dsn-{}", name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.dsn"), dsn).unwrap();
    dir
}

/// The pads of a board file: (net name, layers, x, y, hw, hh, r) by pin, the first piece of each.
fn pads(wb: &str) -> std::collections::HashMap<String, (String, u32, i64, i64, i64, i64, i64)> {
    let (mut nets, mut out, mut last) = (vec![String::new()], std::collections::HashMap::new(), None);
    for l in wb.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w[0] {
            "net" => nets.push(w[2].to_string()),
            "pad" | "item" => {
                let n: Vec<i64> = w[1..8].iter().map(|v| v.parse().unwrap()).collect();
                last = Some((nets[n[0] as usize].clone(), n[1] as u32, n[2], n[3], n[4], n[5], n[6]));
            }
            "pin" => {
                out.entry(w[1].to_string()).or_insert(last.clone().unwrap());
            }
            _ => {}
        }
    }
    out
}

#[test]
fn reads_a_board_as_other_programs_write_it() {
    let dir = folder("read", &example());
    let o = swiftroute(&dir, &["import", "b.dsn"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("4 parts, 13 pads, 4 nets (3 to route, 1 poured), 4 layers"), "{}", text(&o));
    assert!(text(&o).contains("R9"), "a part without a place is named: {}", text(&o));
    let wb = std::fs::read_to_string(dir.join("b.wb")).unwrap();
    let p = pads(&wb);
    let mil = |v: f64| (v * 25_400.0).round() as i64;
    // U1 pin 1 at (200 - 80, 400 + 25) mil, y up from the bottom of an 800 mil board.
    let u = &p["U1.1"];
    assert_eq!((u.0.as_str(), u.1, u.2, u.3), ("DATA_IN", 1, mil(120.0), mil(375.0)));
    assert_eq!((u.4 + u.6, u.5 + u.6), (mil(30.0), mil(12.5)));
    // U2 is on the back: mirrored, then turned by 90°. Pin 1 (-80, 25) goes to (80, 25), then (-25, 80).
    let u = &p["U2.1"];
    assert_eq!((u.0.as_str(), u.1, u.2, u.3), ("DATA_IN", 8, mil(975.0), mil(320.0)));
    assert_eq!((u.4 + u.6, u.5 + u.6), (mil(12.5), mil(30.0)));
    // A drilled pad is on every layer, and turns with its part: (100, 0) by 30°.
    let j = &p["J_1.3"];
    assert_eq!((j.0.as_str(), j.1, j.6), ("VCC", 15, mil(30.0)));
    assert!(j.4 <= 1, "a round pad is a disc, but for a nm of rounding");
    assert!((j.2 - mil(600.0 + 100.0 * 30f64.to_radians().cos())).abs() < 3 && (j.3 - mil(800.0 - 120.0 - 50.0)).abs() < 3);
    // The typed clearance asks for more than the plain one; a net's own width counts.
    assert!(wb.lines().any(|l| l.starts_with("class default:VCC") && l.contains(&format!("width {} clearance {}", mil(16.0), mil(10.0)))), "{}", wb);
    assert!(wb.contains("layer Ground v plane") && wb.contains("zone GND Ground"));
}

#[test]
fn routes_it_and_writes_a_session() {
    let dir = folder("route", &example());
    let o = swiftroute(&dir, &["route", "b.dsn", "--out", "r"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("clearance clean connected 4 of 4"), "{}", text(&o));
    let ses = std::fs::read_to_string(dir.join("r/routes.ses")).unwrap();
    assert_eq!(ses.matches('(').count(), ses.matches(')').count());
    for part in ["(session b", "(resolution mil 100)", "(net \"DATA IN\"", "(net CLK", "(path \"Top Layer\" 800", "(place \"J 1\" 60000 12000 front 30)"] {
        assert!(ses.contains(part), "no `{}` in\n{}", part, ses);
    }
    // Locked copper stays with the program that sent it.
    assert!(!ses.contains("110000 4000"));
    // GND's pads on the outside reach the power layer by vias.
    assert!(ses.contains("(padstack VIA24") && ses.split("(net GND").nth(1).unwrap().split("(net ").next().unwrap().matches("(via VIA24").count() >= 2);
    // Tracks end on pads: U1 pin 1 spans (90, 412.5) to (150, 437.5) mil.
    let corners: Vec<Vec<i64>> = ses.split("(net \"DATA IN\"").nth(1).unwrap().split("(net ").next().unwrap().lines()
        .map(|l| l.split_whitespace().map_while(|w| w.parse().ok()).collect()).filter(|v: &Vec<i64>| v.len() == 2).collect();
    assert!(corners.iter().any(|c| (9000..=15000).contains(&c[0]) && (41250..=43750).contains(&c[1])), "{:?}", corners);
    // The same from the routes, as after an edit.
    let o = swiftroute(&dir, &["ses", "r/board.wb", "r/routes.wr", "again.ses"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(dir.join("again.ses")).unwrap(), ses);
}

#[test]
fn loose_copper_goes_back_when_kept() {
    let dir = folder("keep", &example().replace("(type protect)", "(type route)"));
    for (keep, there) in [("all", true), ("none", false)] {
        let o = swiftroute(&dir, &["route", "b.dsn", "--keep", keep, "--out", keep]);
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        assert_eq!(std::fs::read_to_string(dir.join(keep).join("routes.ses")).unwrap().contains("110000 4000"), there);
    }
}

#[test]
fn broken_files_get_an_answer_not_a_crash() {
    let whole = example();
    let cases = [
        (String::new(), "no list"),
        (String::from("hello"), "no list"),
        (String::from("(session x)"), "not a Specctra design"),
        (String::from(&whole[..whole.len() / 2]), "cut off"),
        (whole.replace("(resolution mil 100)", "(resolution furlong 100)"), "unknown unit"),
        (whole.replace("(padstack OCT", "(padstack OTHER"), "no padstack `OCT`"),
        (whole.replace("(image R ", "(image Q "), "no image `R`"),
        (whole.replace("(boundary (rect pcb 0 0 1200 800))", ""), "no board outline"),
        (whole.replace("200 400 front", "200 4o0 front"), "expected a number"),
    ];
    for (k, (dsn, says)) in cases.iter().enumerate() {
        let dir = folder(&format!("broken{}", k), dsn);
        let o = swiftroute(&dir, &["import", "b.dsn"]);
        assert_eq!(o.status.code(), Some(1), "case {}: {}", k, text(&o));
        assert!(text(&o).contains(says), "case {} should say `{}`: {}", k, says, text(&o));
    }
    // Any one word gone: an error or a board, never a panic (exit 101).
    let words: Vec<usize> = whole.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(k, _)| k).collect();
    let dir = folder("holes", "");
    for w in words.windows(2).filter(|w| w[1] > w[0] + 1).step_by(3) {
        std::fs::write(dir.join("b.dsn"), format!("{}{}", &whole[..w[0]], &whole[w[1]..])).unwrap();
        let o = swiftroute(&dir, &["import", "b.dsn"]);
        assert!(matches!(o.status.code(), Some(0 | 1)), "without `{}`: {}", &whole[w[0]..w[1]], text(&o));
    }
}

/// A chip with a row of pins 0.4 mm apart, turned by `turn` degrees, each pin wired to a pad of its own.
/// `back` is the type of the back layer. Tracks fit between the pins with 0.035 mm to spare.
fn fine_chip(turn: f64, back: &str) -> String {
    let n = 8;
    let pins: String = (0..n).map(|k| format!("(pin PIN {} {} 0)", k + 1, k * 400 - 1400)).collect();
    let far: String = (0..n).map(|k| format!("(pin FAR {} {} 0)", k + 1, k * 1500 - 5250)).collect();
    // The far row runs the other way, so tracks must cross and need the back layer.
    let nets: String = (0..n).map(|k| format!("(net N{} (pins U1-{} J1-{}))", k + 1, k + 1, n - k)).collect();
    format!(
        "(PCB fine (parser (string_quote \")) (resolution um 10) (unit um)
  (structure (layer Top (type signal)) (layer Back (type {back})) (boundary (rect pcb 0 0 20000 20000)) (via VIA)
    (rule (width 180) (clearance 175)))
  (placement (component CHIP (place U1 10037 12013 front {turn})) (component ROW (place J1 10000 3000 front 0)))
  (library (image CHIP {pins}) (image ROW {far})
    (padstack PIN (shape (rect Top -100 -437.5 100 437.5)))
    (padstack FAR (shape (circle Top 900)) (shape (circle Back 900)))
    (padstack VIA (shape (circle Top 508)) (shape (circle Back 508)) (hole 254)))
  (network {nets} (class all {names} (circuit (use_via VIA)) (rule (width 180) (clearance 175)))))
",
        names = (0..n).map(|k| format!("N{} ", k + 1)).collect::<String>()
    )
}

#[test]
fn every_pin_of_a_fine_chip_has_a_way_out() {
    for turn in [0.0, 45.0, 90.0, 30.0] {
        let dir = folder(&format!("fine{turn}"), &fine_chip(turn, "signal"));
        let o = swiftroute(&dir, &["route", "b.dsn", "--out", "r", "--pause", "never"]);
        assert_eq!(o.status.code(), Some(0), "turned {turn}: {}", text(&o));
        // The desk reads the routes back from the file, stubs and all, and judges them by itself.
        let o = swiftroute(&dir, &["verify", "r/board.wb", "r/routes.wr"]);
        assert_eq!(o.status.code(), Some(0), "turned {turn}: {}", text(&o));
        let o = swiftroute(&dir, &["check", "r/state.ws"]);
        assert_eq!(o.status.code(), Some(0), "turned {turn}: {}", text(&o));
    }
}

#[test]
fn a_power_layer_without_a_plane_takes_tracks() {
    let dir = folder("bare", &fine_chip(0.0, "power"));
    let o = swiftroute(&dir, &["route", "b.dsn", "--out", "r", "--pause", "never"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("Back is marked as a power layer but has no plane"), "{}", text(&o));
}
