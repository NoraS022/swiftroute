//! What a Specctra file can't say, from a file beside it: the form, and what it does to a board.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_swiftroute")).current_dir(dir).args(args).output().unwrap()
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

fn example(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples").join(name)).unwrap()
}

fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("extra-{}", name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.dsn"), example("tiny.dsn")).unwrap();
    std::fs::write(dir.join("x.json"), example("tiny.extra.json")).unwrap();
    dir
}

fn import(dir: &Path, json: &str) -> (Option<i32>, String, String) {
    std::fs::write(dir.join("x.json"), json).unwrap();
    let _ = std::fs::remove_file(dir.join("b.wb"));
    let o = run(dir, &["import", "b.dsn", "--extra", "x.json"]);
    (o.status.code(), text(&o), std::fs::read_to_string(dir.join("b.wb")).unwrap_or_default())
}

/// The words after `start` on the board file's line that begins with it.
fn line<'a>(wb: &'a str, start: &str) -> Vec<&'a str> {
    let l = wb.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no `{}` in\n{}", start, wb));
    l[start.len()..].split_whitespace().collect()
}

#[test]
fn the_example_reaches_the_board() {
    let dir = folder("example");
    let (code, says, wb) = import(&dir, &example("tiny.extra.json"));
    assert_eq!(code, Some(0), "{}", says);
    assert!(says.matches("note").count() == 1 && says.contains("R9") && !says.contains("guessed"), "nothing is left open but a part without a place: {}", says);
    assert_eq!(line(&wb, "hole_clearance"), ["250000"]);
    assert_eq!(line(&wb, "copper"), ["35000", "17500", "17500", "35000"]);
    assert_eq!(line(&wb, "gaps"), ["210000", "1065000", "210000"]);
    assert_eq!(line(&wb, "fill"), ["GND", "Ground"]);
    assert!(wb.lines().filter(|l| l.starts_with("hole ")).all(|l| l.ends_with(" 450000")), "the header's holes are 0.9 mm");
    assert!(wb.lines().filter(|l| l.starts_with("class ")).all(|l| l.contains("via 609600 300000")));
    // By hand, outside: U1 is 16.80 mm from the header and takes 1.5 A, U2 11.14 mm and 0.5 A. That makes
    // 25.2 + (25.2 + 5.6) / 2 = 40.6 A mm, and 1.72e-5 * 40.6 / (0.035 * 0.6 * 0.050) = 0.665 mm for the drop.
    // Inside, the heat asks for more. IPC-2221 at 1.2 A and 6 K: (1.2 / (0.024 * 6^0.44))^(1/0.725) = 74.4
    // square mils, 0.689 mils thick: 108 mils or 2.74 mm.
    let want: Vec<f64> = line(&wb, "want VCC").iter().map(|w| w.parse::<f64>().unwrap() / 1e6).collect();
    assert!((want[0] - 0.665).abs() < 0.005 && (want[1] - 2.74).abs() < 0.02, "{:?}", want);
    assert!(line(&wb, "elec CLK")[1].parse::<u64>().unwrap() > 30, "a fast edge is loud");
    assert!(line(&wb, "elec DATA_IN")[2].parse::<u64>().unwrap() > 0, "a sensitive net is soft");
    // Every layer but Ground and its neighbours has no ground beside it; the net's own price counts too.
    assert_eq!(line(&wb, "price DATA_IN"), ["100", "200", "100", "400"]);
    assert_eq!(line(&wb, "group"), ["bus", "0", "5000000", "DATA_IN", "CLK"]);
    // It still routes, with wider copper for VCC.
    let o = run(&dir, &["route", "b.dsn", "--extra", "x.json", "--out", "r", "--pause", "never"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let id = wb.lines().find(|l| l.starts_with("net ") && l.contains(" VCC ")).unwrap().split(' ').nth(1).unwrap().to_string();
    let widest = std::fs::read_to_string(dir.join("r/routes.wr")).unwrap().lines().filter(|l| l.starts_with(&format!("seg {} ", id))).map(|l| l.rsplit(' ').next().unwrap().parse::<u64>().unwrap()).max();
    assert!(widest > Some(500_000), "{:?}", widest);
}

#[test]
fn the_empty_form_can_be_used_and_changes_nothing() {
    let dir = folder("form");
    let o = run(&dir, &["extra", "b.dsn"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let form = std::fs::read_to_string(dir.join("b.extra.json")).unwrap();
    for part in ["\"ROUND60\": null", "\"VIA24\": null", "\"ground\": \"GND\"", "\"VCC\": {\"current\"", "\"CLK\": {\"fast\"", "DATA_IN", "Top Layer, Ground, Inner 2, Bottom Layer"] {
        assert!(form.contains(part), "no {} in\n{}", part, form);
    }
    let routing = |wb: &str| wb.lines().filter(|l| !["copper", "gaps", "height", "near"].contains(&l.split(' ').next().unwrap())).map(String::from).collect::<Vec<_>>();
    assert_eq!(run(&dir, &["import", "b.dsn", "plain.wb"]).status.code(), Some(0));
    let (code, says, wb) = import(&dir, &form);
    assert_eq!(code, Some(0), "{}", says);
    assert!(says.contains("values are still null"), "{}", says);
    assert_eq!(routing(&wb), routing(&std::fs::read_to_string(dir.join("plain.wb")).unwrap()));
    // A form that someone filled in is never written over.
    let o = run(&dir, &["extra", "b.dsn"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(dir.join("b.extra.json")).unwrap(), form);
}

#[test]
fn rules_for_single_nets() {
    let dir = folder("rules");
    let (code, says, wb) = import(&dir, r#"{"nets": {".*": {"priority": 1}, "CLK": {"width_mm": 0.5, "clearance_mm": 0.6, "priority": 9}, "VCC": {"pours": ["Bottom Layer"]}},
        "pairs": [{"nets": ["CLK", "DATA IN"], "gap_mm": 0.2}]}"#);
    assert_eq!(code, Some(0), "{}", says);
    let class = |net: &str| line(&wb, &format!("class {} ", wb.lines().find(|l| l.starts_with("net ") && l.split(' ').nth(2) == Some(net)).unwrap().split(' ').nth(3).unwrap())).join(" ");
    assert!(class("CLK").starts_with("width 500000 clearance 600000") && class("CLK").ends_with("gap 200000 priority 9"), "{}", class("CLK"));
    assert!(class("DATA_IN").ends_with("gap 200000 priority 1"), "{}", class("DATA_IN"));
    assert_eq!(line(&wb, "pair"), ["CLK", "DATA_IN"]);
    assert_eq!(line(&wb, "zone VCC"), ["Bottom", "Layer"].join("_").split(' ').collect::<Vec<_>>());
    assert!(!wb.contains("guard"), "tracks may still run where a pour comes later");
    // What the command line says wins.
    let o = run(&dir, &["import", "b.dsn", "--extra", "x.json", "--hole-clearance", "0.4"]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(line(&std::fs::read_to_string(dir.join("b.wb")).unwrap(), "hole_clearance"), ["400000"]);
}

#[test]
fn an_impedance_sets_the_widths() {
    let dir = folder("ohms");
    let plain = example("tiny.extra.json");
    let json = plain.replace("\"CLK\": {", "\"CLK\": {\"ohms\": 50, ").replace("\"pairs\": []", "\"pairs\": [{\"nets\": [\"DATA_IN\", \"VCC\"], \"ohms\": 90}]");
    let (code, says, wb) = import(&dir, &json);
    assert_eq!(code, Some(0), "{}", says);
    let class = |net: &str| -> Vec<u64> {
        let name = wb.lines().filter(|l| l.starts_with("net ")).map(|l| l.split(' ').collect::<Vec<_>>()).find(|w| w[2] == net).unwrap()[3].to_string();
        line(&wb, &format!("class {} ", name)).iter().filter_map(|w| w.parse().ok()).collect()
    };
    // 0.21 mm over the plane, 1 oz, 4.4, usual mask, ground beside the tracks of that layer only.
    // Hammerstad and Jensen give 0.38 mm without the mask.
    let clk = class("CLK");
    assert!((340_000..380_000).contains(&clk[0]), "{:?}", clk);
    assert!(wb.lines().any(|l| l.starts_with("price CLK 100 900 100 300")), "no plane, three times the price: {}", wb);
    assert!(wb.contains("\npair DATA_IN VCC\n") || wb.contains("\npair VCC DATA_IN\n"), "{}", wb);
    assert!(!wb.contains("\nwant VCC"), "the impedance's width stays");
    // The pair's tracks are a whole number of cells apart on the top layer.
    let (pitch, vcc) = (line(&wb, "pitch ")[0].parse::<u64>().unwrap(), class("VCC"));
    let gap = line(&wb, &format!("class {}", wb.lines().find(|l| l.starts_with("net ") && l.contains(" VCC ")).unwrap().split(' ').nth(3).unwrap())).windows(2).find(|w| w[0] == "gap").unwrap()[1].parse::<u64>().unwrap();
    let off = (vcc[0] + gap) % pitch;
    assert!(off.min(pitch - off) < pitch / 2, "{} {} {}", vcc[0], gap, pitch);
    // The program's own answer on that board file agrees.
    let o = run(&dir, &["ohms", "b.wb", &format!("{}@Top_Layer", clk[0] as f64 / 1e6)]);
    let z: f64 = text(&o).split(' ').nth(1).unwrap().parse().unwrap();
    assert!((z - 50.0).abs() < 0.2, "{}", z);
    assert_eq!(run(&dir, &["ohms", "b.wb", "fifty"]).status.code(), Some(1));
}

#[test]
fn mistakes_are_named() {
    let dir = folder("mistakes");
    for (json, wanted) in [
        ("{\"nets\": {\"CLK\": {\"noise\": 3}}}", "nets.CLK: there is no `noise` here; it takes current, switch, noise_mv"),
        ("{\"nets\": {\"CLK\": {\"noise_mv\": \"3\"}}}", "nets.CLK.noise_mv: expected a number"),
        ("{\"nets\": {\"CLK\": {\"noise_mv\": 0}}}", "above 0"),
        ("{\"nets\": {\"+5V\": {}}}", "no net is called `+5V`"),
        ("{\"nets\": {\"CLK\": {\"layers\": {\"Top\": 200}}}}", "no layer `Top`; the board has Top Layer, Ground"),
        ("{\"board\": {\"copper_mm\": [0.035]}}", "needs 4 numbers"),
        ("{\"board\": {\"via_holes_mm\": {\"VIA24\": 0.7}}}", "doesn't fit"),
        ("{\"ground\": \"GROUND\"}", "there is no net `GROUND`"),
        ("{\n\"board\": {},\n}", "line 3: expected a \"key\""),
        ("{\"board\": {\"er\": [4.4]}, \"nets\": {\"CLK\": {\"ohms\": 50}}}", "board.er needs 3 numbers"),
        ("[]", "expected {...}"),
        ("", "ends too early"),
    ] {
        let (code, says, _) = import(&dir, json);
        assert_eq!(code, Some(1), "{}: {}", json, says);
        assert!(says.contains(wanted), "{} should say `{}`: {}", json, wanted, says);
    }
    // These are no errors, but someone should know.
    for (json, wanted) in [
        ("{\"nets\": {\"SPI_.*\": {\"fast\": true}}}", "no net is called or matches `SPI_.*`"),
        ("{\"nets\": {\"VCC\": {\"current\": {\"avg\": 1, \"from\": [\"J1.3\"]}}}}", "VCC: it has no pin J1.3"),
        ("{\"nets\": {\"VCC\": {\"current\": {\"max\": 1}}}}", "no `avg` yet"),
        ("{\"nets\": {\"CLK\": {\"switch\": {\"dv\": 1}}}}", "no `tr` yet"),
        ("{\"pairs\": [{\"nets\": [\"CLK\", \"CLK2\"]}]}", "isn't two nets"),
    ] {
        let (code, says, _) = import(&dir, json);
        assert_eq!(code, Some(0), "{}: {}", json, says);
        assert!(says.contains(wanted), "{} should say `{}`: {}", json, wanted, says);
    }
    // Any one character gone: an answer, never a panic (exit 101).
    let whole = example("tiny.extra.json");
    for k in (0..whole.len()).step_by(7).filter(|k| whole.is_char_boundary(*k) && whole.is_char_boundary(k + 1)) {
        let (code, says, _) = import(&dir, &format!("{}{}", &whole[..k], &whole[k + 1..]));
        assert!(matches!(code, Some(0 | 1)), "without character {}: {}", k, says);
    }
}
