//! The engine's switch names. The code reads and documents `VICITY_<NAME>`; `JAXE_<NAME>`, the name every switch
//! had before the rename to ViCity, is still taken: [`apply`], first in each program's `main`, copies each
//! `JAXE_<NAME>` to `VICITY_<NAME>` where that is not set. Where both are set, `VICITY_<NAME>` wins.
//!
//! Names without a prefix are never read from the environment: `RT`, `HDR` or `DUMPS` would collide with other
//! programs' variables (the launchers' Advanced switches field takes them; it adds the prefix itself).

use std::ffi::OsString;

/// The prefix of every switch.
pub const PREFIX: &str = "VICITY_";
/// The prefix the switches had before the rename to ViCity, still taken ([`aliases`]).
pub const OLD_PREFIX: &str = "JAXE_";

/// The `VICITY_<NAME>` variables to set for the `JAXE_<NAME>` ones in `vars`: each whose `VICITY_` name is not in
/// `vars` (names compared without letter case, as Windows does), in the order given; the first of two that name
/// one switch. `<NAME>` is upper-cased; a `JAXE_` with nothing after it is no switch.
pub fn aliases<V: Clone>(vars: &[(String, V)]) -> Vec<(String, V)> {
    let mut out: Vec<(String, V)> = Vec::new();
    for (name, value) in vars {
        let rest = match name.get(..OLD_PREFIX.len()) {
            Some(p) if p.eq_ignore_ascii_case(OLD_PREFIX) && name.len() > OLD_PREFIX.len() => {
                &name[OLD_PREFIX.len()..]
            }
            _ => continue,
        };
        let new = format!("{PREFIX}{}", rest.to_ascii_uppercase());
        let taken = |k: &str| k.eq_ignore_ascii_case(&new);
        if vars.iter().any(|(k, _)| taken(k)) || out.iter().any(|(k, _)| taken(k)) {
            continue;
        }
        out.push((new, value.clone()));
    }
    out
}

/// Copies this process's `JAXE_<NAME>` variables to `VICITY_<NAME>` (see [`aliases`]). Only while the process has
/// one thread: called first in `main`.
pub fn apply() {
    let vars: Vec<(String, OsString)> = std::env::vars_os()
        .filter_map(|(k, v)| k.into_string().ok().map(|k| (k, v)))
        .collect();
    for (k, v) in aliases(&vars) {
        // SAFETY: the first thing `main` does, before any thread of ours starts or anything reads the environment.
        unsafe { std::env::set_var(k, v) };
    }
}

#[cfg(test)]
mod tests {
    use super::aliases;

    fn run(vars: &[(&str, &str)]) -> Vec<(String, String)> {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        aliases(&vars)
    }

    fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
        want.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn old_names_become_vicity_names() {
        assert_eq!(
            run(&[("JAXE_CAPTION", "detail")]),
            pairs(&[("VICITY_CAPTION", "detail")])
        );
        assert_eq!(
            run(&[("jaxe_frame_rate", "60")]),
            pairs(&[("VICITY_FRAME_RATE", "60")])
        );
        assert_eq!(run(&[("Jaxe_Hdr", "")]), pairs(&[("VICITY_HDR", "")]));
        assert_eq!(
            run(&[("JAXE_A", "1"), ("PATH", "x"), ("JAXE_B", "2")]),
            pairs(&[("VICITY_A", "1"), ("VICITY_B", "2")])
        );
    }

    #[test]
    fn a_vicity_value_wins() {
        // Both set: the VICITY_ one stays, whatever the order or letter case, empty values too.
        assert_eq!(
            run(&[("JAXE_CAPTION", "old"), ("VICITY_CAPTION", "new")]),
            pairs(&[])
        );
        assert_eq!(
            run(&[("vicity_caption", "new"), ("JAXE_CAPTION", "old")]),
            pairs(&[])
        );
        assert_eq!(
            run(&[("VICITY_CAPTION", ""), ("JAXE_CAPTION", "old")]),
            pairs(&[])
        );
        assert_eq!(
            run(&[
                ("JAXE_RT", "off"),
                ("VICITY_AMBIENT", "0.8"),
                ("JAXE_AMBIENT", "0.5")
            ]),
            pairs(&[("VICITY_RT", "off")])
        );
    }

    #[test]
    fn other_names_are_left_alone() {
        // No bare names, no other prefixes, no prefix alone; one prefix taken off, not two.
        assert_eq!(
            run(&[
                ("RT", "off"),
                ("HDR", "1"),
                ("DUMPS", "1"),
                ("CAPTION", "x")
            ]),
            pairs(&[])
        );
        assert_eq!(
            run(&[
                ("JAXE_", "1"),
                ("JAXE", "1"),
                ("XJAXE_A", "1"),
                ("JAXEA", "1")
            ]),
            pairs(&[])
        );
        assert_eq!(
            run(&[("JAXE_ROOT", "C:\\v")]),
            pairs(&[("VICITY_ROOT", "C:\\v")])
        );
        assert_eq!(
            run(&[("JAXE_VICITY_X", "1")]),
            pairs(&[("VICITY_VICITY_X", "1")])
        );
        assert_eq!(run(&[("VICITY_JAXE_X", "1")]), pairs(&[]));
        assert_eq!(run(&[("J\u{e0}XE_A", "1"), ("JAX\u{e9}", "1")]), pairs(&[]));
    }

    #[test]
    fn the_first_of_two_spellings_is_taken() {
        // Windows keeps one of them; elsewhere the first one given.
        assert_eq!(
            run(&[("JAXE_A", "1"), ("jaxe_a", "2")]),
            pairs(&[("VICITY_A", "1")])
        );
    }

    /// The whole step, in this process: an old name is read by its new one, and a new one set beside it wins.
    #[test]
    fn apply_sets_the_new_names() {
        // SAFETY: names no other test reads; set before the step and read after it, in this test alone.
        unsafe {
            std::env::set_var("JAXE_SWITCHES_TEST_ONLY_OLD", "old");
            std::env::set_var("JAXE_SWITCHES_TEST_BOTH", "old");
            std::env::set_var("VICITY_SWITCHES_TEST_BOTH", "new");
        }
        super::apply();
        assert_eq!(
            std::env::var("VICITY_SWITCHES_TEST_ONLY_OLD").as_deref(),
            Ok("old")
        );
        assert_eq!(
            std::env::var("VICITY_SWITCHES_TEST_BOTH").as_deref(),
            Ok("new")
        );
    }
}
