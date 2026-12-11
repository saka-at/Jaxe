//! Windows' timeout detection and recovery (TDR) for the GPU: its registry
//! values, read once when the host device is made and logged. Read only:
//! nothing here changes them.
//!
//! With `TdrLevel` 0 a GPU that stops answering is never reset, so a hung
//! frame freezes the whole PC and the run never sees a device removal it
//! could report; with 1 a timeout is a blue screen. Both are set by hand
//! (often to keep slow frames from being reset), so the log names them;
//! `TdrDelay` is what gives slow frames room. Ported from VIctory-xmem
//! (`tdr.rs`, GPL-3.0-or-later), re-implemented here.

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};

/// Where Windows keeps the values (under `HKEY_LOCAL_MACHINE`).
const KEY: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";

/// The values as set; `None` where one is not set (or not a DWORD) and
/// Windows uses its default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tdr {
    /// 0 off, 1 blue screen, 2 recover to VGA, 3 recover (the default).
    level: Option<u32>,
    /// Seconds the GPU may take before it counts as hung (default 2).
    delay: Option<u32>,
    /// Seconds a driver call may take (default 5).
    ddi_delay: Option<u32>,
}

impl Tdr {
    fn read() -> Self {
        Tdr {
            level: dword("TdrLevel"),
            delay: dword("TdrDelay"),
            ddi_delay: dword("TdrDdiDelay"),
        }
    }

    /// What a hung GPU would do to the PC with these values, when that is
    /// worse than a device removal the run reports.
    fn warning(&self) -> Option<&'static str> {
        match self.level {
            Some(0) => Some(
                "TdrLevel is 0: Windows never resets a hung GPU, so a GPU hang freezes the whole PC \
                 instead of ending the run with a device removal; delete TdrLevel (or set it to 3) \
                 and raise TdrDelay to give slow frames room",
            ),
            Some(1) => Some(
                "TdrLevel is 1: a GPU timeout stops Windows with a blue screen instead of ending \
                 the run with a device removal; delete TdrLevel (or set it to 3) and raise TdrDelay \
                 to give slow frames room",
            ),
            _ => None,
        }
    }
}

/// The DWORD value `name` under [`KEY`]; `None` when it is missing or not
/// a DWORD.
fn dword(name: &str) -> Option<u32> {
    let wide = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let key = wide(KEY);
    let name = wide(name);
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `key` and `name` are NUL-terminated UTF-16 that outlive the
    // call, and `value` has room for the `size` bytes of a DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

/// A value as logged: its number, or `default` when not set.
fn shown(value: Option<u32>) -> String {
    value.map_or_else(|| "default".to_owned(), |v| v.to_string())
}

/// Logs the values once, and warns when a GPU hang would freeze the PC or
/// stop it with a blue screen.
pub(crate) fn log() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let tdr = Tdr::read();
        tracing::info!(
            level = %shown(tdr.level),
            delay = %shown(tdr.delay),
            ddi_delay = %shown(tdr.ddi_delay),
            "GPU timeout detection (TdrLevel, TdrDelay, TdrDdiDelay; read only)"
        );
        if let Some(warning) = tdr.warning() {
            tracing::warn!("{warning}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(level: Option<u32>) -> Tdr {
        Tdr {
            level,
            ..Tdr::default()
        }
    }

    #[test]
    fn off_and_blue_screen_warn() {
        assert!(level(Some(0)).warning().unwrap().contains("freezes"));
        assert!(level(Some(1)).warning().unwrap().contains("blue screen"));
    }

    #[test]
    fn recovery_and_the_default_do_not_warn() {
        for l in [None, Some(2), Some(3)] {
            assert_eq!(level(l).warning(), None, "TdrLevel {l:?}");
        }
        let long = Tdr {
            level: Some(3),
            delay: Some(60),
            ddi_delay: Some(60),
        };
        assert_eq!(long.warning(), None);
    }

    #[test]
    fn a_missing_value_reads_as_the_default() {
        assert_eq!(dword("VicityTestNoSuchValue"), None);
        assert_eq!(shown(None), "default");
        assert_eq!(shown(Some(60)), "60");
    }
}
