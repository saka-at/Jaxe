//! A scenario file (`tools/gate/scenarios/*.scenario`, tools/gate/README.md "Scenarios") read as `gate.ps1`'s
//! Read-Scenario reads it, for the launcher's Benchmark, which runs the same files. Pure: text in, [`Scenario`] out.
//!
//! The world steps (`teleport`, `time`, `weather`, `route`, `point`) are made by a script of the mod menu's that only
//! the gate writes: they are read only so far as to mark their segment ([`Segment::world`]); `gate.ps1` checks
//! them.

/// The pad's buttons as the layer's script takes them (crates/vicity-hle/src/modules/gameinput/script.rs).
const BUTTONS: [&str; 14] = [
    "A", "B", "X", "Y", "MENU", "VIEW", "UP", "DOWN", "LEFT", "RIGHT", "LEFT_SHOULDER", "RIGHT_SHOULDER", "LEFT_STICK", "RIGHT_STICK",
];

/// One pad step of a segment: seconds from its start, and the step as the layer's `VICITY_INPUT_LIVE` takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub t: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub name: String,
    pub seconds: f64,
    /// Seconds after the world step before the clock starts (8 with a world step and none given, else 0).
    pub settle: f64,
    /// The segment has a world step (a teleport, a time, a weather, a route), its own or the scenario's.
    pub world: bool,
    /// In time order (steps of the same second in the file's order).
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scenario {
    pub name: String,
    /// A preset of the install's `saves\presets` (by name, or a zip's or folder's path), if any.
    pub save: Option<String>,
    /// Launcher settings (vicity.ini's names) for the run, in the file's order (a later one of a name wins).
    pub set: Vec<(String, String)>,
    /// Switches (`VICITY_<NAME>`) for the run.
    pub env: Vec<(String, String)>,
    pub menu_button: String,
    pub menu_period: f64,
    pub warmup: f64,
    pub segments: Vec<Segment>,
    /// The lines without comments and with their spacing made one space: `gate.ps1` hashes them joined by `\n`
    /// (SHA-256 of the UTF-8, `build input=scenario:<hash>`), so that a note changed is no other scenario.
    pub kept: Vec<String>,
}

impl Scenario {
    /// What `gate.ps1` hashes for `build input=scenario:<sha256>`.
    pub fn hashed_text(&self) -> String {
        self.kept.join("\n")
    }

    /// The seconds measured: every segment's.
    pub fn nominal(&self) -> f64 {
        self.segments.iter().map(|s| s.seconds).sum()
    }

    /// Whether a segment needs the mod menu's world steps.
    pub fn has_world(&self) -> bool {
        self.segments.iter().any(|s| s.world)
    }
}

/// `[double]::TryParse` with the invariant culture, between `low` and `high`.
fn number(word: &str, low: f64, high: f64, what: &str) -> Result<f64, String> {
    match word.parse::<f64>() {
        Ok(v) if !v.is_nan() && v >= low && v <= high => Ok(v),
        _ => Err(format!("{what}: `{word}` is not a number from {low} to {high}")),
    }
}

/// `Test-PadStep`: a step as the layer takes it.
pub fn check_pad_step(w: &[&str]) -> Result<(), String> {
    let button = |b: &str| {
        if BUTTONS.contains(&b.to_ascii_uppercase().as_str()) { Ok(()) } else { Err(format!("unknown button `{b}`")) }
    };
    let side = |x: &str| if x == "l" || x == "r" { Ok(()) } else { Err(format!("`{x}` is neither l nor r")) };
    match w.first().copied().unwrap_or("") {
        "press" => {
            if !(2..=3).contains(&w.len()) {
                return Err("press <button> [<ms>]".into());
            }
            button(w[1])?;
            if w.len() == 3 {
                let ok = w[2].len() <= 5 && !w[2].is_empty() && w[2].bytes().all(|b| b.is_ascii_digit());
                let ms: u32 = if ok { w[2].parse().unwrap_or(0) } else { 0 };
                if !(1..=60_000).contains(&ms) {
                    return Err(format!("press: `{}` is not a whole number of ms from 1 to 60000", w[2]));
                }
            }
            Ok(())
        }
        "down" | "up" => {
            if w.len() != 2 {
                return Err(format!("{} <button>", w[0]));
            }
            button(w[1])
        }
        "stick" => {
            if w.len() != 4 {
                return Err("stick <l|r> <x> <y>".into());
            }
            side(w[1])?;
            number(w[2], -1.0, 1.0, "stick")?;
            number(w[3], -1.0, 1.0, "stick").map(drop)
        }
        "trigger" => {
            if w.len() != 3 {
                return Err("trigger <l|r> <v>".into());
            }
            side(w[1])?;
            number(w[2], 0.0, 1.0, "trigger").map(drop)
        }
        other => Err(format!("`{other}` is no pad step (press, down, up, stick, trigger; in small letters)")),
    }
}

fn is_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn is_word(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// Reads a scenario file; `file_name` is its name without `.scenario` (the scenario's name without a `name` line).
pub fn parse(file_name: &str, text: &str) -> Result<Scenario, String> {
    let mut sc = Scenario {
        name: file_name.to_owned(),
        save: None,
        set: Vec::new(),
        env: Vec::new(),
        menu_button: "A".into(),
        menu_period: 3.0,
        warmup: 10.0,
        segments: Vec::new(),
        kept: Vec::new(),
    };
    // Settles given, by segment (-1: none given).
    let mut settles: Vec<f64> = Vec::new();
    let mut own_world: Vec<bool> = Vec::new();
    let mut scenario_world = false;
    // (Pad steps with their place in the file, sorted at the end.)
    let mut steps: Vec<Vec<(f64, usize, String)>> = Vec::new();
    for (n, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        sc.kept.push(line.split_whitespace().collect::<Vec<_>>().join(" "));
        let w: Vec<&str> = line.split_whitespace().collect();
        let rest = line[w[0].len()..].trim();
        let at = |e: String| format!("line {} `{line}`: {e}", n + 1);
        if w[0].starts_with(|c: char| c.is_ascii_digit()) {
            let Some(seg) = sc.segments.last() else { return Err(at("a pad step outside a segment".into())) };
            let t = number(w[0], 0.0, seg.seconds, "time").map_err(at)?;
            check_pad_step(&w[1..]).map_err(at)?;
            let list = steps.last_mut().expect("a list for each segment");
            let k = list.len();
            list.push((t, k, w[1..].join(" ")));
            continue;
        }
        let in_seg = !sc.segments.is_empty();
        match w[0].to_ascii_lowercase().as_str() {
            "name" => {
                if !is_name(rest) {
                    return Err(at("a name of letters, digits, _ . -".into()));
                }
                sc.name = rest.to_owned();
            }
            "save" => sc.save = Some(rest.to_owned()).filter(|s| !s.is_empty()),
            "set" => {
                let (k, v) = rest.split_once('=').ok_or_else(|| at("set <Setting>=<value>".into()))?;
                let k = k.trim();
                if !is_word(k) {
                    return Err(at("set <Setting>=<value>".into()));
                }
                // (An ordered table, as the gate's: a later value of a name takes the earlier one's place.)
                match sc.set.iter_mut().find(|(sk, _)| sk == k) {
                    Some(slot) => slot.1 = v.trim().to_owned(),
                    None => sc.set.push((k.to_owned(), v.trim().to_owned())),
                }
            }
            "env" => {
                let (k, v) = rest.split_once('=').ok_or_else(|| at("env VICITY_<NAME>=<value> (no ;)".into()))?;
                let k = k.trim();
                if !k.starts_with("VICITY_") || !is_word(&k["VICITY_".len()..]) || v.contains(';') {
                    return Err(at("env VICITY_<NAME>=<value> (no ;)".into()));
                }
                match sc.env.iter_mut().find(|(ek, _)| ek == k) {
                    Some(slot) => slot.1 = v.trim().to_owned(),
                    None => sc.env.push((k.to_owned(), v.trim().to_owned())),
                }
            }
            "menu" => {
                if w.len() != 5 || w[1] != "press" || w[3] != "every" {
                    return Err(at("menu press <button> every <seconds>".into()));
                }
                check_pad_step(&["press", w[2]]).map_err(at)?;
                sc.menu_button = w[2].to_ascii_uppercase();
                sc.menu_period = number(w[4], 1.0, 60.0, "menu").map_err(at)?;
            }
            "warmup" => sc.warmup = number(rest, 0.0, 600.0, "warmup").map_err(at)?,
            "segment" => {
                if w.len() != 3 || !is_name(w[1]) {
                    return Err(at("segment <name> <seconds> (a name of letters, digits, _ . -)".into()));
                }
                if sc.segments.iter().any(|s| s.name == w[1]) {
                    return Err(at(format!("two segments named {}", w[1])));
                }
                let seconds = number(w[2], 5.0, 3600.0, "segment").map_err(at)?;
                sc.segments.push(Segment { name: w[1].to_owned(), seconds, settle: 0.0, world: false, steps: Vec::new() });
                settles.push(-1.0);
                own_world.push(false);
                steps.push(Vec::new());
            }
            "settle" => {
                if !in_seg {
                    return Err(at("settle outside a segment".into()));
                }
                *settles.last_mut().expect("a segment") = number(rest, 0.0, 120.0, "settle").map_err(at)?;
            }
            // The world steps: before the first segment, `time` and `weather` hold for every segment.
            "time" | "weather" if !in_seg => scenario_world = true,
            "teleport" | "time" | "weather" | "route" | "point" => {
                if !in_seg {
                    return Err(at(format!("{} outside a segment", w[0])));
                }
                *own_world.last_mut().expect("a segment") = true;
            }
            _ => return Err(at(format!("`{}` is no scenario word", w[0]))),
        }
    }
    for (i, seg) in sc.segments.iter_mut().enumerate() {
        seg.world = own_world[i] || scenario_world;
        seg.settle = if settles[i] >= 0.0 { settles[i] } else if seg.world { 8.0 } else { 0.0 };
        let mut list = std::mem::take(&mut steps[i]);
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        seg.steps = list.into_iter().map(|(t, _, text)| Step { t, text }).collect();
    }
    Ok(sc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_scenarios_read() {
        let spin = parse("spin", include_str!("../../gate/scenarios/spin.scenario")).unwrap();
        assert_eq!(spin.name, "spin");
        assert_eq!(spin.save, None);
        assert_eq!(spin.segments.len(), 1);
        assert_eq!(spin.segments[0].steps, vec![Step { t: 0.0, text: "stick r 0.6 0".into() }]);
        assert!(!spin.has_world());
        assert_eq!(spin.nominal(), 60.0);
        let city = parse("city", include_str!("../../gate/scenarios/city.scenario")).unwrap();
        assert_eq!(city.save.as_deref(), Some("progress-70"));
        assert!(city.segments.iter().all(|s| s.world && s.settle == 10.0));
        let bench = parse("bench", include_str!("../../gate/scenarios/bench.scenario")).unwrap();
        assert_eq!(bench.name, "bench");
        assert!(!bench.has_world());
        assert!(bench.save.is_some());
        assert!(bench.set.iter().any(|(k, v)| k == "FrameGen" && v == "Off"));
    }

    #[test]
    fn what_the_gate_hashes() {
        let sc = parse("x", "# a note\r\nname  spin   # its name\r\n\r\nwarmup 10\r\nsegment spin 60\r\n0  stick r 0.6 0\r\n").unwrap();
        assert_eq!(sc.hashed_text(), "name spin\nwarmup 10\nsegment spin 60\n0 stick r 0.6 0");
    }

    #[test]
    fn steps_sorted_and_checked() {
        let sc = parse("x", "segment a 30\n20 press A\n5 stick r 0.5 0\n5 press B 200\nsegment b 10\n").unwrap();
        let a: Vec<&str> = sc.segments[0].steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(a, ["stick r 0.5 0", "press B 200", "press A"]);
        assert_eq!(sc.segments[1].steps.len(), 0);
        assert_eq!(sc.name, "x");
        for bad in [
            "0 press A",
            "segment a 30\n40 press A",
            "segment a 30\n1 press Q",
            "segment a 30\n1 stick r 2 0",
            "segment a 30\n1 Press A",
            "segment a 3",
            "segment a 30\nsegment a 30",
            "teleport 1 2 3",
            "set =x",
            "env FOO=1",
            "env VICITY_X=a;b",
            "whatever",
            "menu press A every 0.5",
        ] {
            assert!(parse("x", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn settings_switches_and_world() {
        let sc = parse("x", "set FrameRate = Uncapped\nset Profile=High end\nset FrameRate=60\nset Extra=\nenv VICITY_PERF_LOG=1\nweather RAIN\nsegment a 30\nsegment b 30\nsettle 3\n").unwrap();
        assert_eq!(
            sc.set,
            vec![("FrameRate".into(), "60".into()), ("Profile".into(), "High end".into()), ("Extra".into(), String::new())]
        );
        assert_eq!(sc.env, vec![("VICITY_PERF_LOG".into(), "1".into())]);
        assert!(sc.segments.iter().all(|s| s.world));
        assert_eq!((sc.segments[0].settle, sc.segments[1].settle), (8.0, 3.0));
    }
}
