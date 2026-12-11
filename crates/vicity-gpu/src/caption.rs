//! The game window's caption: ViCity, the facts of the session as they are in effect, then the
//! frame rate, updated once a second (`host`'s meter), for example
//! `ViCity | Series X | High end | RT on | FSR 4.1 Quality | 30 fps (60 with frame generation)`.
//!
//! Each fact is what the layer found in effect, not what was asked for: the console the title
//! runs as (`--console`), host ray tracing as set up ([`crate::rt::state`]: said only once it is
//! known), the upscaler whose dispatch last answered the title's live FidelityFX context
//! ([`crate::dlss::answering`]) with the version its runtime runs and the mode its last
//! dispatch's sizes make, and frame generation as presented ([`crate::fgrate`]). A fact not
//! known is left out. `VICITY_CAPTION_NOTE` is a short text from the launcher (its profile and
//! Detail preset, which the layer cannot know), shown as given: control characters dropped,
//! cut to [`NOTE_MAX`] characters.
//!
//! `VICITY_CAPTION` picks the form ([`Form`]): unset, the facts and the frame rate; `detail`, the
//! milliseconds and draws a frame after them as well (too long for a 1280-wide window's title
//! bar with every fact present); `short`, the window's own text followed by
//! ` | ViCity 30 fps 33.3 ms/frame 4000 draws/frame` as it was; `off`, the window's own text left
//! alone. [`text`] makes the caption from [`Facts`] and nothing else.

use crate::console::Console;
use crate::fgrate::Second;

/// The longest note shown, in characters.
pub(crate) const NOTE_MAX: usize = 40;

/// What the caption says (`VICITY_CAPTION`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// ViCity, the facts and the frame rate (the default).
    Facts,
    /// As [`Form::Facts`], then the milliseconds and draws a frame.
    Detail,
    /// The window's own text, then ` | vicity` and the frame rate, milliseconds and draws.
    Short,
    /// The window's own text, untouched.
    Off,
}

impl Form {
    /// The form a `VICITY_CAPTION` value names; anything else (or unset) the default.
    pub(crate) fn named(value: Option<&str>) -> Form {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("detail" | "long") => Form::Detail,
            Some("short" | "old") => Form::Short,
            Some("off" | "0" | "false") => Form::Off,
            _ => Form::Facts,
        }
    }

    /// The form of this run.
    pub(crate) fn of_run() -> Form {
        static FORM: std::sync::OnceLock<Form> = std::sync::OnceLock::new();
        *FORM.get_or_init(|| Form::named(std::env::var("VICITY_CAPTION").ok().as_deref()))
    }
}

/// The upscaler answering the title: its name, its runtime's version and its quality mode,
/// each as known.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Upscaler {
    pub name: &'static str,
    pub version: Option<String>,
    pub mode: Option<String>,
}

/// What the caption is made from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Facts {
    pub console: Console,
    /// Host ray tracing on or off; `None` while not known.
    pub rt: Option<bool>,
    pub upscaler: Option<Upscaler>,
    /// The launcher's note as given (cleaned by [`text`]).
    pub note: String,
    /// The title's frames a second, the milliseconds and draws a frame.
    pub fps: f64,
    pub ms: f64,
    pub draws: f64,
    pub fg: Second,
}

/// The caption for `form`, with `own` the window's own text; `None` for [`Form::Off`].
pub(crate) fn text(form: Form, own: &str, facts: &Facts) -> Option<String> {
    let rate = crate::fgrate::rate(facts.fps, &facts.fg);
    let tail = format!("{:.1} ms/frame {:.0} draws/frame", facts.ms, facts.draws);
    if form == Form::Off {
        return None;
    }
    if form == Form::Short {
        return Some(format!("{own} | ViCity {rate} {tail}"));
    }
    let mut parts = vec!["ViCity".to_owned(), console_name(facts.console).to_owned()];
    let note = note(&facts.note);
    if !note.is_empty() {
        parts.push(note);
    }
    match facts.rt {
        Some(true) => parts.push("RT on".to_owned()),
        Some(false) => parts.push("RT off".to_owned()),
        None => {}
    }
    if let Some(up) = &facts.upscaler {
        let mut s = up.name.to_owned();
        for word in [&up.version, &up.mode].into_iter().flatten() {
            s.push(' ');
            s.push_str(word);
        }
        parts.push(s);
    }
    parts.push(rate);
    if form == Form::Detail {
        parts.push(tail);
    }
    Some(parts.join(" | "))
}

/// The console as the caption names it.
fn console_name(console: Console) -> &'static str {
    match console {
        Console::SeriesX => "Series X",
        Console::SeriesS => "Series S",
    }
}

/// The note as shown: control characters dropped (tabs and line breaks as spaces), runs of spaces made one, trimmed, and cut to
/// [`NOTE_MAX`] characters.
pub(crate) fn note(given: &str) -> String {
    let mut out = String::new();
    for c in given.chars() {
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else if !c.is_control() && !invisible(c) {
            out.push(c);
        }
    }
    let cut: String = out.chars().take(NOTE_MAX).collect();
    cut.trim_end().to_owned()
}

/// A format character that shows nothing but can reorder or hide the text around it (direction marks and
/// overrides, zero-width characters, the soft hyphen, the byte order mark).
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{61C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

/// A runtime's version name as the caption shows it: its first number, to two parts ("4.1.0"
/// and "FSR 4.1.0.123" give "4.1", "2" gives "2"); `None` without a number.
pub(crate) fn short_version(name: &str) -> Option<String> {
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let run: String = name[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let parts: Vec<&str> = run.split('.').filter(|p| !p.is_empty()).take(2).collect();
    Some(parts.join("."))
}

/// The quality mode an upscale from a render size to an output `ratio` times its width is
/// (FidelityFX's and DLSS's modes by their scale; the F3 panel's names too).
pub(crate) fn mode_by_ratio(ratio: f64) -> &'static str {
    match ratio {
        r if r >= 2.8 => "Ultra Performance",
        r if r >= 1.9 => "Performance",
        r if r >= 1.62 => "Balanced",
        r if r >= 1.42 => "Quality",
        r if r >= 1.15 => "Ultra Quality",
        _ => "Native AA",
    }
}

/// XeSS's name of a mode ("ultra quality plus", "native AA") with its words capitalised.
pub(crate) fn mode_words(name: &str) -> String {
    name.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The upscaler answering now, from the layer's state; `None` while none answers.
pub(crate) fn upscaler_now() -> Option<Upscaler> {
    let answer = crate::dlss::answering()?;
    let [rw, ow] = answer.widths;
    let by_ratio =
        (rw > 0 && ow > 0).then(|| mode_by_ratio(f64::from(ow) / f64::from(rw)).to_owned());
    let version = answer.version.as_deref().and_then(short_version);
    let (name, mode) = match answer.upscaler {
        crate::dlss::DLSS => ("DLSS", by_ratio),
        crate::dlss::FSR => ("FSR", by_ratio),
        // XeSS's mode is the one its context was made with.
        crate::dlss::XESS => ("XeSS", crate::xess::mode().map(mode_words).or(by_ratio)),
        _ => return None,
    };
    Some(Upscaler {
        name,
        version,
        mode,
    })
}

/// The launcher's note (`VICITY_CAPTION_NOTE`), read once.
pub(crate) fn note_of_run() -> &'static str {
    static NOTE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NOTE.get_or_init(|| std::env::var("VICITY_CAPTION_NOTE").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fg(generated: f64, multiplier: u32, refresh_hz: Option<f64>, held: bool) -> Second {
        Second {
            generated,
            multiplier,
            refresh_hz,
            held,
        }
    }

    fn up(name: &'static str, version: Option<&str>, mode: Option<&str>) -> Upscaler {
        Upscaler {
            name,
            version: version.map(str::to_owned),
            mode: mode.map(str::to_owned),
        }
    }

    fn facts(
        console: Console,
        rt: Option<bool>,
        upscaler: Option<Upscaler>,
        note: &str,
        fg: Second,
    ) -> Facts {
        Facts {
            console,
            rt,
            upscaler,
            note: note.to_owned(),
            fps: 30.0,
            ms: 33.3,
            draws: 4000.0,
            fg,
        }
    }

    #[test]
    fn the_examples() {
        let on = fg(30.0, 2, Some(60.0), true);
        let f = facts(
            Console::SeriesX,
            Some(true),
            Some(up("FSR", Some("4.1"), Some("Quality"))),
            "High end",
            on,
        );
        assert_eq!(
            text(Form::Facts, "Americas", &f).unwrap(),
            "ViCity | Series X | High end | RT on | FSR 4.1 Quality | 30 fps (60 with frame generation, held to \
             the 60 Hz display)"
        );
        assert_eq!(
            text(Form::Detail, "Americas", &f).unwrap(),
            "ViCity | Series X | High end | RT on | FSR 4.1 Quality | 30 fps (60 with frame generation, held to \
             the 60 Hz display) | 33.3 ms/frame 4000 draws/frame"
        );
        assert_eq!(
            text(Form::Short, "Americas", &f).unwrap(),
            "Americas | ViCity 30 fps (60 with frame generation, held to the 60 Hz display) 33.3 ms/frame 4000 \
             draws/frame"
        );
        assert_eq!(text(Form::Off, "Americas", &f), None);
    }

    #[test]
    fn short_is_the_old_caption() {
        let off = fg(0.0, 1, Some(60.0), false);
        let mut f = facts(Console::SeriesS, None, None, "", off);
        (f.fps, f.ms, f.draws) = (44.6, 22.4, 6000.0);
        let own = "Americas";
        assert_eq!(
            text(Form::Short, own, &f).unwrap(),
            format!("{own}{}", crate::fgrate::caption(44.6, 22.4, 6000.0, &off))
        );
    }

    #[test]
    fn every_combination() {
        let consoles = [
            (Console::SeriesX, "Series X"),
            (Console::SeriesS, "Series S"),
        ];
        let rts = [
            (Some(true), Some("RT on")),
            (Some(false), Some("RT off")),
            (None, None),
        ];
        let ups = [
            (None, None),
            (
                Some(up("FSR", Some("4.1"), Some("Quality"))),
                Some("FSR 4.1 Quality"),
            ),
            (
                Some(up("FSR", None, Some("Performance"))),
                Some("FSR Performance"),
            ),
            (Some(up("FSR", Some("3.1"), None)), Some("FSR 3.1")),
            (
                Some(up("DLSS", None, Some("Ultra Quality"))),
                Some("DLSS Ultra Quality"),
            ),
            (
                Some(up("XeSS", Some("2.1"), Some("Balanced"))),
                Some("XeSS 2.1 Balanced"),
            ),
            (
                Some(up("XeSS", None, Some("Native AA"))),
                Some("XeSS Native AA"),
            ),
        ];
        let fgs = [
            (fg(0.0, 1, Some(60.0), false), "30 fps"),
            (
                fg(30.0, 2, Some(60.0), true),
                "30 fps (60 with frame generation, held to the 60 Hz display)",
            ),
            (
                fg(30.0, 2, None, false),
                "30 fps (60 with frame generation)",
            ),
            (
                fg(0.0, 2, None, false),
                "30 fps (frame generation on, none generated)",
            ),
        ];
        let long = "Ultra, Ultra detail and a great deal more than fits in a title bar";
        let notes = [
            ("", None),
            ("Low end, Medium detail", Some("Low end, Medium detail")),
            (long, Some(&long[..40])),
        ];
        for (console, console_text) in consoles {
            for (rt, rt_text) in &rts {
                for (u, u_text) in &ups {
                    for (g, g_text) in &fgs {
                        for (n, n_text) in &notes {
                            let f = facts(console, *rt, u.clone(), n, *g);
                            let mut want = vec!["ViCity", console_text];
                            want.extend(n_text.map(str::trim_end));
                            want.extend(*rt_text);
                            want.extend(*u_text);
                            want.push(g_text);
                            let want = want.join(" | ");
                            assert_eq!(text(Form::Facts, "Americas", &f).unwrap(), want);
                            assert_eq!(
                                text(Form::Detail, "Americas", &f).unwrap(),
                                format!("{want} | 33.3 ms/frame 4000 draws/frame")
                            );
                            assert!(!want.contains("vicity") && !want.contains("Americas"));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_longest_caption_fits_a_1280_title_bar() {
        // Every fact at its longest. A 1280-wide window's title bar has about 1,100 pixels beside its icon and
        // buttons, about 165 characters of the caption font at 100 % (Segoe UI, 9 pt, about 6.5 pixels a character).
        let f = facts(
            Console::SeriesX,
            Some(false),
            Some(up("XeSS", Some("2.1"), Some("Ultra Quality Plus"))),
            &"x".repeat(80),
            fg(130.0, 4, Some(144.0), false),
        );
        let t = text(Form::Facts, "", &f).unwrap();
        assert!(t.chars().count() <= 165, "{} {t}", t.chars().count());
    }

    #[test]
    fn notes_are_cleaned_and_cut() {
        assert_eq!(note(""), "");
        assert_eq!(note("   "), "");
        assert_eq!(note("High end"), "High end");
        assert_eq!(
            note("  High\tend,\r\n\u{7}Medium  detail "),
            "High end, Medium detail"
        );
        assert_eq!(note("a\u{0}b\u{1b}[31mc"), "ab[31mc");
        assert_eq!(note("High\u{202E}dne\u{200B} hgiH\u{FEFF}"), "Highdne hgiH");
        assert_eq!(note(&"é".repeat(100)).chars().count(), NOTE_MAX);
        // A cut that ends at a space leaves none behind.
        assert_eq!(
            note(&format!("{} tail", "a".repeat(NOTE_MAX - 1))),
            "a".repeat(NOTE_MAX - 1)
        );
    }

    #[test]
    fn versions_and_modes() {
        assert_eq!(short_version("4.1.0").as_deref(), Some("4.1"));
        assert_eq!(short_version("3.1.4").as_deref(), Some("3.1"));
        assert_eq!(short_version("FSR 4.0.2 (driver)").as_deref(), Some("4.0"));
        assert_eq!(short_version("2").as_deref(), Some("2"));
        assert_eq!(short_version("v2.1.0.12").as_deref(), Some("2.1"));
        assert_eq!(short_version("?"), None);
        assert_eq!(short_version(""), None);
        assert_eq!(mode_by_ratio(1.0), "Native AA");
        assert_eq!(mode_by_ratio(1.3), "Ultra Quality");
        assert_eq!(mode_by_ratio(1.5), "Quality");
        assert_eq!(mode_by_ratio(1.7), "Balanced");
        assert_eq!(mode_by_ratio(2.0), "Performance");
        assert_eq!(mode_by_ratio(3.0), "Ultra Performance");
        assert_eq!(mode_words("ultra quality plus"), "Ultra Quality Plus");
        assert_eq!(mode_words("native AA"), "Native AA");
    }

    #[test]
    fn forms_by_name() {
        assert_eq!(Form::named(None), Form::Facts);
        assert_eq!(Form::named(Some("")), Form::Facts);
        assert_eq!(Form::named(Some("on")), Form::Facts);
        assert_eq!(Form::named(Some(" Detail ")), Form::Detail);
        assert_eq!(Form::named(Some("SHORT")), Form::Short);
        assert_eq!(Form::named(Some("old")), Form::Short);
        assert_eq!(Form::named(Some("off")), Form::Off);
        assert_eq!(Form::named(Some("0")), Form::Off);
    }
}
