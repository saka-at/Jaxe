//! `jaxe.ini`: the settings file `jaxe.ps1` reads and writes (one `Key=value` per
//! line, UTF-8 with a byte-order mark, as Windows PowerShell's
//! `Set-Content -Encoding UTF8` writes it). Both launchers share it, so a key
//! this one does not know is kept as it is, in its place.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

/// The file's entries in their order.
pub type Entries = Vec<(String, String)>;

fn is_key(k: &str) -> bool {
    !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Reads the file; a missing file is no entries. Lines that are not
/// `Key=value` (the launcher writes none) are dropped, as `jaxe.ps1` drops them.
pub fn load(path: &Path) -> io::Result<Entries> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut out: Entries = Vec::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if !is_key(k) {
            continue;
        }
        // A key written twice: the last one counts (as `jaxe.ps1` reads it).
        if let Some(slot) = out.iter_mut().find(|(ok, _)| ok == k) {
            slot.1 = v.to_owned();
        } else {
            out.push((k.to_owned(), v.to_owned()));
        }
    }
    Ok(out)
}

/// Puts `updates` over the file's entries (new keys at the end) and writes it
/// whole, through a temporary file so a crash never leaves half a file.
pub fn save(path: &Path, updates: &BTreeMap<String, String>) -> io::Result<Entries> {
    let mut entries = load(path)?;
    for (k, v) in updates {
        if !is_key(k) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a settings key: {k:?}"),
            ));
        }
        // One line per key: a line break in a value would split it in two.
        let v: String = v
            .chars()
            .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
            .collect();
        if let Some(slot) = entries.iter_mut().find(|(ek, _)| ek == k) {
            slot.1 = v;
        } else {
            entries.push((k.clone(), v));
        }
    }
    let mut text = String::from("\u{feff}");
    for (k, v) in &entries {
        text.push_str(k);
        text.push('=');
        text.push_str(v);
        text.push_str("\r\n");
    }
    let tmp = path.with_extension("ini.tmp");
    fs::write(&tmp, text.as_bytes())?;
    fs::rename(&tmp, path)?;
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_unknown_keys_and_bom() {
        let dir = std::env::temp_dir().join(format!("vicity-ini-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("jaxe.ini");
        fs::write(
            &p,
            "\u{feff}GameDir=D:\\Spiele\\Ä\r\nOddKey=1\r\nnot a line\r\nProfile=Auto\r\n",
        )
        .unwrap();
        let mut up = BTreeMap::new();
        up.insert("Profile".to_owned(), "High end".to_owned());
        up.insert("NewKey".to_owned(), "a\nb".to_owned());
        save(&p, &up).unwrap();
        let bytes = fs::read(&p).unwrap();
        assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let text = String::from_utf8(bytes[3..].to_vec()).unwrap();
        assert_eq!(
            text,
            "GameDir=D:\\Spiele\\Ä\r\nOddKey=1\r\nProfile=High end\r\nNewKey=a b\r\n"
        );
        assert!(save(&p, &BTreeMap::from([("bad key".to_owned(), String::new())])).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_file_is_empty() {
        assert!(
            load(Path::new("Z:\\definitely\\not\\here.ini"))
                .unwrap()
                .is_empty()
        );
    }
}
