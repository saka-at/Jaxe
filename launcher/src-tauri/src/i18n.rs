//! The launcher's texts in the classic launcher's eleven languages: the same tables as the window's
//! (`src/locales/<code>.json`, read by `src/i18n.ts`), picked by the `Language` setting both launchers share. English
//! is the source and the fallback: a key a language lacks (or has empty) gives the English text.
//!
//! `tr!("key")`, `tr!("key", name = value, ...)` for the placeholders (`{name}`), and `trn!("key", n, ...)` for a text
//! that depends on a number (`key.one`, `key.few`, `key.many`, `key.other`; {n} is passed). Logs, crash reports and
//! the JSON of `--info` and `--plan` stay English.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The languages in the classic launcher's order: the name vicity.ini stores, and the file's code.
pub const LANGUAGES: [(&str, &str); 11] = [
    ("English", "en"),
    ("Español", "es"),
    ("Português", "pt"),
    ("Français", "fr"),
    ("Русский", "ru"),
    ("Deutsch", "de"),
    ("Türkçe", "tr"),
    ("简体中文", "zh-Hans"),
    ("繁體中文", "zh-Hant"),
    ("한국어", "ko"),
    ("日本語", "ja"),
];

const FILES: [&str; 11] = [
    include_str!("../../src/locales/en.json"),
    include_str!("../../src/locales/es.json"),
    include_str!("../../src/locales/pt.json"),
    include_str!("../../src/locales/fr.json"),
    include_str!("../../src/locales/ru.json"),
    include_str!("../../src/locales/de.json"),
    include_str!("../../src/locales/tr.json"),
    include_str!("../../src/locales/zh-Hans.json"),
    include_str!("../../src/locales/zh-Hant.json"),
    include_str!("../../src/locales/ko.json"),
    include_str!("../../src/locales/ja.json"),
];

type Table = HashMap<String, String>;

fn tables() -> &'static [Table] {
    static T: OnceLock<Vec<Table>> = OnceLock::new();
    T.get_or_init(|| {
        FILES
            .iter()
            .map(|f| serde_json::from_str(f).unwrap_or_default())
            .collect()
    })
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// A saved value as vicity.ps1 reads it: a " (Spanish)" an older classic launcher left is dropped.
pub fn language_name(v: &str) -> &str {
    // As vicity.ps1: `-replace '\s*\([^)]+\)$', ''` (the window's languageName does the same).
    let v = v.trim();
    match (v.strip_suffix(')'), v.rfind('(')) {
        (Some(inner), Some(i)) if i + 1 < inner.len() && !inner[i + 1..].contains(')') => {
            v[..i].trim_end()
        }
        _ => v,
    }
}

/// Picks the language by its saved name; an unknown one is English, as in vicity.ps1.
pub fn set_language(name: &str) {
    CURRENT.store(index(name), Ordering::Relaxed);
}

/// The picked language's code (`en`, `de`, `zh-Hans`, ...).
pub fn code() -> &'static str {
    LANGUAGES
        .get(CURRENT.load(Ordering::Relaxed))
        .map_or("en", |(_, c)| *c)
}

/// The place of a language in `LANGUAGES` by its saved name (English for one not known).
fn index(name: &str) -> usize {
    let n = language_name(name);
    LANGUAGES.iter().position(|(l, _)| *l == n).unwrap_or(0)
}

fn look(lang: usize, key: &str) -> String {
    look_in(tables(), lang, key)
}

fn look_in(t: &[Table], lang: usize, key: &str) -> String {
    if let Some(v) = t
        .get(lang)
        .and_then(|t| t.get(key))
        .filter(|v| !v.is_empty())
    {
        return v.clone();
    }
    // English has every key the code asks for (the tests below check it); the key itself is the last resort.
    t[0].get(key)
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| key.to_owned())
}

fn fill(text: String, args: &[(&str, &dyn Display)]) -> String {
    if args.is_empty() {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text.as_str();
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let value = after.find('}').and_then(|close| {
            args.iter()
                .find(|(n, _)| *n == &after[..close])
                .map(|(_, v)| (close, v))
        });
        match value {
            Some((close, v)) => {
                out.push_str(&v.to_string());
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text of `key` in the picked language, its placeholders filled in (see `tr!`).
pub fn text(key: &str, args: &[(&str, &dyn Display)]) -> String {
    text_in(CURRENT.load(Ordering::Relaxed), key, args)
}

fn text_in(lang: usize, key: &str, args: &[(&str, &dyn Display)]) -> String {
    let out = fill(look(lang, key), args);
    twin(lang, &out, || fill(look(0, key), args));
    out
}

thread_local! {
    /// While [`with_english`] runs on this thread: each text made in a language other than English, with its English.
    static TWINS: RefCell<Option<Vec<(String, String)>>> = const { RefCell::new(None) };
}

fn twin(lang: usize, shown: &str, english: impl FnOnce() -> String) {
    if lang == 0 || shown.trim().is_empty() {
        return;
    }
    TWINS.with_borrow_mut(|t| {
        if let Some(t) = t {
            let english = english();
            if english != shown {
                t.push((shown.to_owned(), english));
            }
        }
    });
}

/// The English of the texts a call made in the picked language (see [`with_english`]).
pub struct English(Vec<(String, String)>);

impl English {
    /// `s` with each text the call made in the picked language put back into English (the longest first, so a text
    /// made around another one is turned whole, then the one inside it). What the call did not make (a message of
    /// Windows) stays as it is.
    pub fn of(&self, s: &str) -> String {
        let mut out = s.to_owned();
        for (shown, english) in &self.0 {
            out = out.replace(shown.as_str(), english);
        }
        out
    }
}

/// Runs `f` and keeps the English of the texts it makes on this thread: for what goes into a file the developers
/// read (the Tune report), where `f` gives the player's language.
pub fn with_english<T>(f: impl FnOnce() -> T) -> (T, English) {
    let outer = TWINS.with_borrow_mut(|t| t.replace(Vec::new()));
    let r = f();
    let mut twins = TWINS.with_borrow_mut(Option::take).unwrap_or_default();
    TWINS.with_borrow_mut(|t| {
        *t = outer;
        if let Some(t) = t {
            t.extend(twins.iter().cloned());
        }
    });
    twins.sort_by_key(|(shown, _)| std::cmp::Reverse(shown.len()));
    (r, English(twins))
}

/// The plural form of a language for `n` (the CLDR categories the eleven languages use); `src/i18n.ts` has the same.
pub fn plural(code: &str, n: u64) -> &'static str {
    match code {
        "en" | "de" | "es" | "tr" => {
            if n == 1 {
                "one"
            } else {
                "other"
            }
        }
        "fr" | "pt" => {
            if n <= 1 {
                "one"
            } else {
                "other"
            }
        }
        "ru" => {
            let (d, h) = (n % 10, n % 100);
            if d == 1 && h != 11 {
                "one"
            } else if (2..=4).contains(&d) && !(12..=14).contains(&h) {
                "few"
            } else {
                "many"
            }
        }
        _ => "other",
    }
}

/// The text of `key` for the number `n` (passed as {n}), see `trn!`.
pub fn text_n(key: &str, n: u64, args: &[(&str, &dyn Display)]) -> String {
    let lang = CURRENT.load(Ordering::Relaxed);
    let out = text_n_in(lang, key, n, args);
    twin(lang, &out, || text_n_in(0, key, n, args));
    out
}

fn text_n_in(lang: usize, key: &str, n: u64, args: &[(&str, &dyn Display)]) -> String {
    let t = tables();
    let own = t[lang]
        .get(&format!("{key}.{}", plural(LANGUAGES[lang].1, n)))
        .or_else(|| t[lang].get(&format!("{key}.other")))
        .filter(|v| !v.is_empty())
        .cloned();
    let text = own.unwrap_or_else(|| {
        let p = plural("en", n);
        t[0].get(&format!("{key}.{p}"))
            .or_else(|| t[0].get(&format!("{key}.other")))
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    });
    let mut all: Vec<(&str, &dyn Display)> = vec![("n", &n)];
    all.extend_from_slice(args);
    fill(text, &all)
}

/// `tr!("key")` or `tr!("key", name = value, ...)`: the text in the picked language, its `{name}`s filled in.
macro_rules! tr {
    ($key:literal) => {
        $crate::i18n::text($key, &[])
    };
    ($key:literal, $($name:ident = $val:expr),+ $(,)?) => {
        $crate::i18n::text($key, &[$((stringify!($name), &$val as &dyn std::fmt::Display)),+])
    };
}

/// `trn!("key", n)` or `trn!("key", n, name = value, ...)`: the plural form of `key` for `n`, with {n} filled in.
macro_rules! trn {
    ($key:literal, $n:expr) => {
        $crate::i18n::text_n($key, ($n) as u64, &[])
    };
    ($key:literal, $n:expr, $($name:ident = $val:expr),+ $(,)?) => {
        $crate::i18n::text_n($key, ($n) as u64, &[$((stringify!($name), &$val as &dyn std::fmt::Display)),+])
    };
}

pub(crate) use {tr, trn};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    fn src() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("src")
    }

    fn table(code: &str) -> serde_json::Map<String, serde_json::Value> {
        let p = src().join("locales").join(format!("{code}.json"));
        let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        match serde_json::from_str(&text) {
            Ok(serde_json::Value::Object(m)) => m,
            other => panic!("{code}.json is not one flat object: {other:?}"),
        }
    }

    fn strings(code: &str) -> BTreeMap<String, String> {
        table(code)
            .into_iter()
            .map(|(k, v)| match v {
                serde_json::Value::String(s) => (k, s),
                other => panic!("{code}.json: {k} is not a text: {other}"),
            })
            .collect()
    }
    use std::collections::BTreeMap;

    fn holes(s: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut rest = s;
        while let Some(o) = rest.find('{') {
            let after = &rest[o + 1..];
            match after.find('}') {
                Some(c)
                    if c > 0
                        && after[..c]
                            .chars()
                            .all(|x| x.is_ascii_alphanumeric() || x == '_') =>
                {
                    out.insert(after[..c].to_owned());
                    rest = &after[c + 1..];
                }
                _ => rest = after,
            }
        }
        out
    }

    const PLURAL_EXTRA: [&str; 4] = ["zero", "two", "few", "many"];

    /// `key.few` (or another plural form English does not use) of a key whose `.other` English has.
    fn plural_base<'a>(key: &'a str, en: &BTreeMap<String, String>) -> Option<&'a str> {
        let (base, form) = key.rsplit_once('.')?;
        (PLURAL_EXTRA.contains(&form) && en.contains_key(&format!("{base}.other"))).then_some(base)
    }

    #[test]
    fn every_language_has_every_english_key_and_no_other() {
        let en = strings("en");
        assert!(!en.is_empty());
        for (k, v) in &en {
            assert!(!v.trim().is_empty(), "en.json: {k} is empty");
        }
        let mut problems = Vec::new();
        for (name, code) in &LANGUAGES[1..] {
            let t = strings(code);
            for k in en.keys() {
                match t.get(k) {
                    None => problems.push(format!("{code} ({name}): {k} is missing")),
                    Some(v) if v.trim().is_empty() => {
                        problems.push(format!("{code}: {k} is empty"))
                    }
                    _ => {}
                }
            }
            for k in t.keys() {
                if !en.contains_key(k) && plural_base(k, &en).is_none() {
                    problems.push(format!("{code}: {k} is not an English key"));
                }
            }
        }
        assert!(
            problems.is_empty(),
            "{} problems:\n{}",
            problems.len(),
            problems.join("\n")
        );
    }

    #[test]
    fn placeholders_match_english() {
        let en = strings("en");
        let mut problems = Vec::new();
        for (_, code) in &LANGUAGES[1..] {
            for (k, v) in strings(code) {
                let want = match en.get(&k) {
                    Some(e) => e,
                    None => match plural_base(&k, &en) {
                        Some(b) => &en[&format!("{b}.other")],
                        None => continue,
                    },
                };
                // English's own plural forms agree with each other: every form names the same placeholders.
                if holes(&v) != holes(want) {
                    problems.push(format!(
                        "{code}: {k}: {:?} against English {:?}",
                        holes(&v),
                        holes(want)
                    ));
                }
            }
        }
        for (k, v) in &en {
            if let Some((base, "one")) = k.rsplit_once('.')
                && let Some(o) = en.get(&format!("{base}.other"))
                && holes(v) != holes(o)
            {
                problems.push(format!(
                    "en: {k} and {base}.other name different placeholders"
                ));
            }
        }
        assert!(
            problems.is_empty(),
            "{} problems:\n{}",
            problems.len(),
            problems.join("\n")
        );
    }

    #[test]
    fn plural_keys_are_whole() {
        // A plural text has `.one` and `.other` in English (every form names {n}, so 21 in Russian reads right).
        let en = strings("en");
        let mut problems = Vec::new();
        for (k, v) in &en {
            if let Some((base, form)) = k.rsplit_once('.')
                && (form == "one" || form == "other")
            {
                let other = if form == "one" { "other" } else { "one" };
                if !en.contains_key(&format!("{base}.{other}")) {
                    problems.push(format!("{k} has no {base}.{other}"));
                }
                if !holes(v).contains("n") {
                    problems.push(format!("{k} does not name {{n}}"));
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn english_turns_what_a_call_made_back_into_english() {
        let de = index("Deutsch");
        let (made, english) = with_english(|| {
            let inner = text_in(de, "start.pick_game_dir", &[]);
            text_in(de, "start.spawn_failed", &[("error", &inner)])
        });
        let want = text_in(
            0,
            "start.spawn_failed",
            &[("error", &text_in(0, "start.pick_game_dir", &[]))],
        );
        assert_ne!(made, want);
        assert_eq!(english.of(&made), want);
        // Around it, what the call did not make stays.
        assert_eq!(
            english.of(&format!("x: {made} (5)")),
            format!("x: {want} (5)")
        );
        // Nothing is kept outside the call.
        let _ = text_in(de, "start.pick_game_dir", &[]);
        assert!(TWINS.with_borrow(Option::is_none));
    }

    #[test]
    fn a_missing_key_falls_back_to_english() {
        // Made-up tables: German has one text, another empty, and lacks the third.
        let en: Table = [("a", "Apple"), ("b", "Bee"), ("c", "Cat {name}")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
        let de: Table = [("a", "Apfel"), ("b", "")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
        let t = [en, de];
        assert_eq!(look_in(&t, 1, "a"), "Apfel");
        assert_eq!(look_in(&t, 1, "b"), "Bee");
        assert_eq!(fill(look_in(&t, 1, "c"), &[("name", &"Tom")]), "Cat Tom");
        // With the real tables every English key gives a text in every language, never the key or nothing.
        let real = tables();
        for (k, v) in &real[0] {
            for (lang, (_, code)) in LANGUAGES.iter().enumerate() {
                let got = look_in(real, lang, k);
                assert!(!got.is_empty() && (got != *k || v == k), "{code}: {k}");
            }
        }
    }

    #[test]
    fn names_and_forms() {
        assert_eq!(language_name("Español (Spanish)"), "Español");
        assert_eq!(language_name(" Deutsch "), "Deutsch");
        assert_eq!(language_name("Español(Spanish) "), "Español");
        assert_eq!(language_name("Español ()"), "Español ()");
        assert_eq!(language_name("A (b) (c)"), "A (b)");
        // (The language picked is the process's: the tests, run side by side, leave it English.)
        assert_eq!(index("Nope"), 0);
        assert_eq!(LANGUAGES[index("日本語 (Japanese)")].1, "ja");
        assert_eq!(LANGUAGES[index("Deutsch")].1, "de");
        assert_eq!(plural("ru", 1), "one");
        assert_eq!(plural("ru", 21), "one");
        assert_eq!(plural("ru", 3), "few");
        assert_eq!(plural("ru", 12), "many");
        assert_eq!(plural("ru", 5), "many");
        assert_eq!(plural("fr", 0), "one");
        assert_eq!(plural("en", 0), "other");
        assert_eq!(plural("ja", 1), "other");
        assert_eq!(
            fill("{a} and {b} {c}".into(), &[("a", &1), ("b", &"x")]),
            "1 and x {c}"
        );
    }

    /// Every key the code names (`t("…")`, `tn("…")`, `th("…")` in the window, `tr!("…")` and `trn!("…")` here) is
    /// in English, and every setting the window shows has its label and help text.
    #[test]
    fn every_key_the_code_uses_is_in_english() {
        let en = strings("en");
        let mut problems = Vec::new();
        for (file, text) in sources() {
            for (key, plural) in used_keys(&text) {
                let ok = if plural {
                    en.contains_key(&format!("{key}.one"))
                        && en.contains_key(&format!("{key}.other"))
                } else {
                    en.contains_key(&key)
                };
                if !ok {
                    problems.push(format!("{file}: \"{key}\" is not in en.json"));
                }
            }
        }
        let schema = std::fs::read_to_string(src().join("schema.ts")).unwrap();
        for key in schema_keys(&schema) {
            for k in [format!("lbl.{key}"), format!("help.{key}")] {
                if !en.contains_key(&k) {
                    problems.push(format!("schema.ts: {k} is not in en.json"));
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// The window's and the backend's sources (tests left out).
    fn sources() -> Vec<(String, String)> {
        let mut out = Vec::new();
        for dir in [src(), Path::new(env!("CARGO_MANIFEST_DIR")).join("src")] {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
                if ext != "ts" && ext != "rs" {
                    continue;
                }
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                if name == "i18n.rs" || name == "i18n.ts" {
                    continue;
                }
                let mut text = std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n");
                if ext == "rs"
                    && let Some(i) = text.find("#[cfg(test)]\nmod tests")
                {
                    text.truncate(i);
                }
                out.push((name, text));
            }
        }
        out
    }

    /// `(key, plural)` of every literal key: `t("k"`, `th("k"`, `tn("k"`, `tr!("k"`, `trn!("k"`.
    fn used_keys(text: &str) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        let b = text.as_bytes();
        for (i, _) in text.match_indices('(') {
            let head = &text[..i];
            let name_start = head
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '!'))
                .map_or(0, |j| j + 1);
            let name = &head[name_start..];
            let plural = match name {
                "t" | "th" | "tr!" => false,
                "tn" | "trn!" => true,
                _ => continue,
            };
            // `.t(` or `x.tn(` is something else.
            if name_start > 0 && b[name_start - 1] == b'.' {
                continue;
            }
            let rest = text[i + 1..].trim_start();
            if let Some(r) = rest.strip_prefix('"')
                && let Some(end) = r.find('"')
            {
                out.push((r[..end].to_owned(), plural));
            }
        }
        out
    }

    fn schema_keys(schema: &str) -> Vec<String> {
        schema
            .match_indices("{ key: \"")
            .filter_map(|(i, m)| {
                let r = &schema[i + m.len()..];
                let e = r.find('"')?;
                // The profile cards (`{ key: "Auto", id: "auto" }`) are not settings rows.
                (!r[e..].starts_with("\", id:")).then(|| r[..e].to_owned())
            })
            .collect()
    }

    /// Texts a player reads that are not behind a key: a later change that writes one into the code fails here.
    /// Kept out: comments, the tests, keys, and lines marked `i18n-ignore` or between `i18n-ignore-start` and
    /// `i18n-ignore-end` (names, values the engine reads, logs, made-up data of the dev preview).
    #[test]
    fn no_text_without_a_key() {
        let mut problems = Vec::new();
        for (file, text) in sources() {
            let mut ignored = Vec::new();
            let mut region = false;
            for line in text.lines() {
                if line.contains("i18n-ignore-start") {
                    region = true;
                }
                ignored.push(region || line.contains("i18n-ignore"));
                if line.contains("i18n-ignore-end") {
                    region = false;
                }
            }
            for (line, piece) in pieces(&text, file.ends_with(".ts")) {
                if !ignored.get(line).copied().unwrap_or(false) && looks_like_text(&piece) {
                    problems.push(format!("{file}:{}: {}", line + 1, piece.trim()));
                }
            }
        }
        assert!(
            problems.is_empty(),
            "{} texts without a key (put them in src/locales/en.json, or mark a line that is not for the player \
             with i18n-ignore):\n{}",
            problems.len(),
            problems.join("\n")
        );
    }

    /// A small lexer: the strings of a source file (in TypeScript also its templates, and the text between tags and
    /// in title / aria-label / placeholder / alt of the HTML in them), with the line each starts on. The keys of
    /// `t`, `th`, `tn`, `tr!` and `trn!` are left out.
    struct Lexer<'a> {
        cs: Vec<char>,
        i: usize,
        line: usize,
        ts: bool,
        out: &'a mut Vec<(usize, String)>,
    }

    fn pieces(src: &str, ts: bool) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        let mut lx = Lexer {
            cs: src.chars().collect(),
            i: 0,
            line: 0,
            ts,
            out: &mut out,
        };
        lx.code(false);
        out
    }

    impl Lexer<'_> {
        fn peek(&self, k: usize) -> Option<char> {
            self.cs.get(self.i + k).copied()
        }
        fn bump(&mut self) -> Option<char> {
            let c = self.cs.get(self.i).copied();
            if c == Some('\n') {
                self.line += 1;
            }
            self.i += 1;
            c
        }
        /// The last non-blank character before `i`, and the code before it (for key calls and regular expressions).
        fn before(&self, i: usize) -> String {
            let from = i.saturating_sub(40);
            self.cs[from..i]
                .iter()
                .collect::<String>()
                .trim_end()
                .to_owned()
        }
        fn key_call(&self, at: usize) -> bool {
            let b = self.before(at);
            ["t(", "th(", "tn(", "tr!(", "trn!("].iter().any(|p| {
                b.ends_with(p)
                    && !b[..b.len() - p.len()].ends_with(|x: char| {
                        x.is_ascii_alphanumeric() || x == '_' || x == '.' || x == '$'
                    })
            })
        }
        /// Code until the end, or (in a template's `${`) until its closing brace.
        fn code(&mut self, inner: bool) {
            let mut depth = 0usize;
            while let Some(c) = self.peek(0) {
                match c {
                    '/' if self.peek(1) == Some('/') => {
                        while self.peek(0).is_some_and(|c| c != '\n') {
                            self.bump();
                        }
                    }
                    '/' if self.peek(1) == Some('*') => {
                        self.bump();
                        self.bump();
                        while self.peek(0).is_some()
                            && !(self.peek(0) == Some('*') && self.peek(1) == Some('/'))
                        {
                            self.bump();
                        }
                        self.bump();
                        self.bump();
                    }
                    '/' if self.ts && self.regex_here() => self.regex(),
                    '"' => self.string('"'),
                    '\'' if self.ts => self.string('\''),
                    '\'' => self.rust_char(),
                    '`' if self.ts => self.template(),
                    'r' if !self.ts
                        && matches!(self.peek(1), Some('"') | Some('#'))
                        && !self
                            .i
                            .checked_sub(1)
                            .and_then(|j| self.cs.get(j))
                            .is_some_and(|x| x.is_alphanumeric() || *x == '_') =>
                    {
                        self.raw_string()
                    }
                    '{' => {
                        depth += 1;
                        self.bump();
                    }
                    '}' => {
                        if inner && depth == 0 {
                            self.bump();
                            return;
                        }
                        depth = depth.saturating_sub(1);
                        self.bump();
                    }
                    _ => {
                        self.bump();
                    }
                }
            }
        }
        fn regex_here(&self) -> bool {
            if matches!(self.peek(1), Some('/') | Some('*')) {
                return false;
            }
            let b = self.before(self.i);
            b.is_empty()
                || b.ends_with(|c: char| "(,=:[!&|?{};+-*%<>~^".contains(c))
                || b.ends_with("return")
        }
        fn regex(&mut self) {
            self.bump();
            let mut class = false;
            while let Some(c) = self.bump() {
                match c {
                    '\\' => {
                        self.bump();
                    }
                    '[' => class = true,
                    ']' => class = false,
                    '/' if !class => break,
                    '\n' => break,
                    _ => {}
                }
            }
        }
        fn string(&mut self, q: char) {
            let at = self.i;
            let line = self.line;
            self.bump();
            let mut body = String::new();
            while let Some(c) = self.bump() {
                if c == q {
                    break;
                }
                if c == '\\' {
                    // An escaped line end continues a Rust string: the next line's indent is not part of it.
                    if self.peek(0) == Some('\n') {
                        while self.peek(0).is_some_and(char::is_whitespace) {
                            self.bump();
                        }
                        continue;
                    }
                    if let Some(n) = self.bump() {
                        body.push(match n {
                            'n' => '\n',
                            other => other,
                        });
                    }
                    continue;
                }
                if c == '\n' && self.ts {
                    break;
                }
                body.push(c);
            }
            if !self.key_call(at) {
                self.emit(line, &body, self.ts && body.contains('<'));
            }
        }
        fn rust_char(&mut self) {
            // 'a', '\n', '\'' or a lifetime ('a): none of them a string.
            self.bump();
            if self.peek(0) == Some('\\') {
                while let Some(c) = self.bump() {
                    if c == '\'' {
                        break;
                    }
                }
            } else if self.peek(1) == Some('\'') {
                self.bump();
                self.bump();
            }
        }
        fn raw_string(&mut self) {
            let line = self.line;
            self.bump();
            let mut hashes = 0;
            while self.peek(0) == Some('#') {
                hashes += 1;
                self.bump();
            }
            self.bump();
            let end: String = std::iter::once('"')
                .chain(std::iter::repeat_n('#', hashes))
                .collect();
            let mut body = String::new();
            while self.peek(0).is_some() {
                let rest: String = self.cs[self.i..(self.i + end.len()).min(self.cs.len())]
                    .iter()
                    .collect();
                if rest == end {
                    for _ in 0..end.len() {
                        self.bump();
                    }
                    break;
                }
                body.push(self.bump().unwrap());
            }
            self.emit(line, &body, false);
        }
        /// A template: its text, with each `${...}` (lexed as code) a break.
        fn template(&mut self) {
            let line = self.line;
            self.bump();
            let mut body = String::new();
            while let Some(c) = self.peek(0) {
                if c == '`' {
                    self.bump();
                    break;
                }
                if c == '\\' {
                    self.bump();
                    if let Some(n) = self.bump() {
                        body.push(n);
                    }
                    continue;
                }
                if c == '$' && self.peek(1) == Some('{') {
                    self.bump();
                    self.bump();
                    let from = self.line;
                    self.code(true);
                    body.push('\u{1}');
                    // The lines the expression took, so a piece after it has its own line.
                    body.extend(std::iter::repeat_n('\n', self.line - from));
                    continue;
                }
                body.push(c);
                self.bump();
            }
            self.emit(line, &body, true);
        }
        fn emit(&mut self, line: usize, body: &str, html: bool) {
            let parts = if html {
                html_text(body)
            } else {
                vec![(0, body.to_owned())]
            };
            for (off, part) in parts {
                let l = line + body[..off].matches('\n').count();
                for (k, p) in part.split('\u{1}').enumerate() {
                    let before = part
                        .split('\u{1}')
                        .take(k)
                        .map(|x| x.matches('\n').count())
                        .sum::<usize>();
                    self.out.push((l + before, p.to_owned()));
                }
            }
        }
    }

    /// The text of HTML: what is between tags, and the values of title, aria-label, placeholder and alt; each with
    /// its byte offset.
    fn html_text(body: &str) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        let b = body.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < b.len() {
            let tag = b[i] == b'<'
                && b.get(i + 1)
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'/' || *c == b'!');
            if !tag {
                i += 1;
                continue;
            }
            out.push((start, body[start..i].to_owned()));
            let end = body[i..].find('>').map_or(b.len(), |e| i + e);
            let t = &body[i..end];
            for attr in ["title=\"", "aria-label=\"", "placeholder=\"", "alt=\""] {
                if let Some(a) = t.find(attr) {
                    let v = &t[a + attr.len()..];
                    out.push((
                        i + a + attr.len(),
                        v[..v.find('"').unwrap_or(v.len())].to_owned(),
                    ));
                }
            }
            i = end + 1;
            start = i.min(b.len());
        }
        if start < b.len() {
            out.push((start, body[start..].to_owned()));
        }
        out
    }

    /// Two or more words of letters with a capital first (a sentence or a label), or four words in any case.
    fn looks_like_text(s: &str) -> bool {
        let s = s.trim();
        let words: Vec<&str> = s
            .split(|c: char| c.is_whitespace())
            .filter(|w| !w.is_empty())
            .collect();
        let wordy = |w: &&str| {
            let w = w.trim_matches(|c: char| ".,:;!?()'\"…".contains(c));
            w.len() >= 2
                && w.chars()
                    .all(|c| c.is_alphabetic() || c == '\'' || c == '-')
        };
        let n = words.iter().filter(|w| wordy(w)).count();
        let first_cap =
            s.chars().next().is_some_and(char::is_uppercase) && words.first().is_some_and(wordy);
        // Code (paths, selectors, format strings) is not text: few letters among other signs.
        let letters = s.chars().filter(|c| c.is_alphabetic() || *c == ' ').count();
        let mostly_words = letters * 10 >= s.chars().count() * 8;
        mostly_words && ((first_cap && n >= 2 && words.len() >= 2) || n >= 4)
    }
}
