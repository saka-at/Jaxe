//! `VICITY_<NAME>` environment variables as the engine's `JAXE_<NAME>` switches, so a player who sets variables
//! by hand can use the build's own prefix. Run first in `main`, before anything reads a switch. A `JAXE_<NAME>`
//! given explicitly wins. Names without a prefix are never read from the environment: `RT`, `HDR` or `DUMPS`
//! would collide with other programs' variables (the launchers' Advanced switches field takes them; it adds the
//! prefix itself).

use std::ffi::OsString;

/// The `JAXE_<NAME>` variables to set for the `VICITY_<NAME>` ones in `vars`: each whose `JAXE_` name is not in
/// `vars` (names compared without letter case, as Windows does), in the order given; the first of two that name
/// one switch. `<NAME>` is upper-cased; a `VICITY_` with nothing after it is no switch.
pub fn aliases<V: Clone>(vars: &[(String, V)]) -> Vec<(String, V)> {
    let mut out: Vec<(String, V)> = Vec::new();
    for (name, value) in vars {
        let rest = match name.get(..7) {
            Some(p) if p.eq_ignore_ascii_case("VICITY_") && name.len() > 7 => &name[7..],
            _ => continue,
        };
        let jaxe = format!("JAXE_{}", rest.to_ascii_uppercase());
        let taken = |k: &str| k.eq_ignore_ascii_case(&jaxe);
        if vars.iter().any(|(k, _)| taken(k)) || out.iter().any(|(k, _)| taken(k)) {
            continue;
        }
        out.push((jaxe, value.clone()));
    }
    out
}

/// Copies this process's `VICITY_<NAME>` variables to `JAXE_<NAME>` (see [`aliases`]). Only while the process has
/// one thread: called first in `main`.
pub fn apply() {
    let vars: Vec<(String, OsString)> =
        std::env::vars_os().filter_map(|(k, v)| k.into_string().ok().map(|k| (k, v))).collect();
    for (k, v) in aliases(&vars) {
        // SAFETY: the first thing `main` does, before any thread of ours starts or anything reads the environment.
        unsafe { std::env::set_var(k, v) };
    }
}

#[cfg(test)]
mod tests {
    use super::aliases;

    fn run(vars: &[(&str, &str)]) -> Vec<(String, String)> {
        let vars: Vec<(String, String)> = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        aliases(&vars)
    }

    fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
        want.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn vicity_names_become_jaxe_names() {
        assert_eq!(run(&[("VICITY_CAPTION", "detail")]), pairs(&[("JAXE_CAPTION", "detail")]));
        assert_eq!(run(&[("vicity_frame_rate", "60")]), pairs(&[("JAXE_FRAME_RATE", "60")]));
        assert_eq!(run(&[("Vicity_Hdr", "")]), pairs(&[("JAXE_HDR", "")]));
        assert_eq!(
            run(&[("VICITY_A", "1"), ("PATH", "x"), ("VICITY_B", "2")]),
            pairs(&[("JAXE_A", "1"), ("JAXE_B", "2")])
        );
    }

    #[test]
    fn an_explicit_jaxe_value_wins() {
        assert_eq!(run(&[("VICITY_CAPTION", "mine"), ("JAXE_CAPTION", "set")]), pairs(&[]));
        assert_eq!(run(&[("jaxe_caption", "set"), ("VICITY_CAPTION", "mine")]), pairs(&[]));
        assert_eq!(run(&[("JAXE_CAPTION", ""), ("VICITY_CAPTION", "mine")]), pairs(&[]));
        assert_eq!(
            run(&[("VICITY_RT", "off"), ("JAXE_AMBIENT", "0.8"), ("VICITY_AMBIENT", "0.5")]),
            pairs(&[("JAXE_RT", "off")])
        );
    }

    #[test]
    fn other_names_are_left_alone() {
        // No bare names, no other prefixes, no prefix alone; one prefix taken off, not two.
        assert_eq!(run(&[("RT", "off"), ("HDR", "1"), ("DUMPS", "1"), ("CAPTION", "x")]), pairs(&[]));
        assert_eq!(run(&[("VICITY_", "1"), ("VICITY", "1"), ("XVICITY_A", "1"), ("VICITYA", "1")]), pairs(&[]));
        assert_eq!(run(&[("VICITY_ROOT", "C:\\v")]), pairs(&[("JAXE_ROOT", "C:\\v")]));
        assert_eq!(run(&[("VICITY_JAXE_X", "1")]), pairs(&[("JAXE_JAXE_X", "1")]));
        assert_eq!(run(&[("JAXE_VICITY_X", "1")]), pairs(&[]));
        assert_eq!(run(&[("V\u{e9}CITY_A", "1"), ("VICIT\u{e9}", "1")]), pairs(&[]));
    }

    #[test]
    fn the_first_of_two_spellings_is_taken() {
        // Windows keeps one of them; elsewhere the first one given.
        assert_eq!(run(&[("VICITY_A", "1"), ("vicity_a", "2")]), pairs(&[("JAXE_A", "1")]));
    }
}
