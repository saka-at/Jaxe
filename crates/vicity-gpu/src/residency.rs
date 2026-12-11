//! Video memory residency priorities (`ID3D12Device1::SetResidencyPriority`,
//! upstream #1450).
//!
//! Every heap and committed resource starts at `D3D12_RESIDENCY_PRIORITY_NORMAL`.
//! When the card's memory runs short (8 to 12 GB cards), the system's video
//! memory manager then treats render targets, depth buffers and the layer's
//! card heaps like cold streamed textures or upload memory, and may page a
//! target out to the PC's memory, which every later frame pays for. The
//! tiers below, all in D3D12's guaranteed range (`LOW` to `HIGH`; `MAXIMUM`
//! is not guaranteed everywhere):
//!
//! - [`Priority::Critical`] (`HIGH`): committed render targets, depth
//!   textures and their twins, the sharpening and frame generation surfaces,
//!   and the card heaps of placed buffers.
//! - [`Priority::Elevated`] (between `NORMAL` and `HIGH`): textures and
//!   buffers shaders write, and buffers in the card's memory the CPU maps.
//! - default `NORMAL`, untouched: read-only and streamed textures, so the
//!   system trims cold textures before hot targets.
//! - [`Priority::Low`] (`LOW`): upload, read-back and shared system memory.
//!
//! The priorities only matter when the system must evict: on a card with
//! room nothing changes but one call at each heap's or resource's making.
//! A placed resource has no priority of its own; its heap's counts.
//! On by default; `VICITY_RESIDENCY_PRIORITY=0` (or off/false/no) turns it off.
//! The shared alias pool's heaps ([`alias_pool`]) have a switch of their own.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESIDENCY_PRIORITY, D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_LOW, ID3D12Device, ID3D12Device1,
    ID3D12Heap, ID3D12Pageable, ID3D12Resource,
};
use windows::core::Interface;

/// Halfway between `D3D12_RESIDENCY_PRIORITY_NORMAL` (`0x7800_0000`) and
/// `D3D12_RESIDENCY_PRIORITY_HIGH` (`0xA001_0000`).
const PRIORITY_ELEVATED: D3D12_RESIDENCY_PRIORITY = D3D12_RESIDENCY_PRIORITY(0x9000_0000_u32 as i32);

/// A residency tier for a committed resource or a heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Priority {
    Critical,
    Elevated,
    Low,
}

impl Priority {
    const fn raw(self) -> D3D12_RESIDENCY_PRIORITY {
        match self {
            Self::Critical => D3D12_RESIDENCY_PRIORITY_HIGH,
            Self::Elevated => PRIORITY_ELEVATED,
            Self::Low => D3D12_RESIDENCY_PRIORITY_LOW,
        }
    }
}

/// Cleared once the runtime says it has no `ID3D12Device1` or no
/// `SetResidencyPriority`.
static SUPPORTED: AtomicBool = AtomicBool::new(true);

fn flag_on(value: Option<&str>) -> bool {
    value.map(str::trim).is_none_or(|v| {
        v != "0" && !v.eq_ignore_ascii_case("off") && !v.eq_ignore_ascii_case("false") && !v.eq_ignore_ascii_case("no")
    })
}

/// Whether the priorities are set (`VICITY_RESIDENCY_PRIORITY`, on unless 0).
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = flag_on(std::env::var("VICITY_RESIDENCY_PRIORITY").ok().as_deref());
        tracing::info!(on, "residency: card memory priorities by kind (VICITY_RESIDENCY_PRIORITY)");
        on
    })
}

/// Whether the heaps the title's alias pool's host copies share
/// (`crate::poolheap`, on cards with a budget under
/// `crate::cardmem::SHARE_UNDER`) are [`Priority::Critical`], as the
/// committed render targets and depth buffers they stand for are
/// (`VICITY_RESIDENCY_ALIAS_POOL`, on unless 0; needs
/// `VICITY_RESIDENCY_PRIORITY` on).
///
/// At the default priority that heap (about 0.5 GiB of every pass's
/// targets) ranks under the card heaps of placed buffers, and is what the
/// system moves to the PC's memory when a new heap needs room. Figures of
/// the fork this is ported from, on a card of 8 GB (budget under 10 GiB):
/// a kernel trace showed a 512 MiB heap of the pool at the default
/// priority moved off the card for two new 128 MiB heaps of the high one,
/// then the wait for the card at 90 to 128 ms a frame; side by side,
/// without this 25.9 fps fell to 7.7 with the wait at 98 ms, with it
/// 26.5 fps fell only to 18 to 20 with the wait at 3 to 15 ms. Cards of
/// 12 to 16 GB, which share the pool here and not there, are unmeasured.
/// Ported from a fork of this layer (GPL-3.0-or-later, its issues #3789
/// and #4650).
pub(crate) fn alias_pool() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = alias_pool_on(enabled(), std::env::var("VICITY_RESIDENCY_ALIAS_POOL").ok().as_deref());
        tracing::info!(
            on,
            "residency: the shared alias pool's heaps at the render targets' priority (VICITY_RESIDENCY_ALIAS_POOL)"
        );
        on
    })
}

/// [`alias_pool`]'s rule: the priorities on, and its own switch not off.
fn alias_pool_on(priorities: bool, value: Option<&str>) -> bool {
    priorities && flag_on(value)
}

/// The tier of a committed texture by its `D3D12_RESOURCE_FLAGS`, `None` to
/// leave a read-only or streamed texture at the default.
pub(crate) fn for_texture_flags(flags: u32) -> Option<Priority> {
    const ALLOW_RENDER_TARGET: u32 = 0x1;
    const ALLOW_DEPTH_STENCIL: u32 = 0x2;
    const ALLOW_UNORDERED_ACCESS: u32 = 0x4;
    if flags & (ALLOW_RENDER_TARGET | ALLOW_DEPTH_STENCIL) != 0 {
        Some(Priority::Critical)
    } else if flags & ALLOW_UNORDERED_ACCESS != 0 {
        Some(Priority::Elevated)
    } else {
        None
    }
}

/// Sets the priority of a committed resource (never a placed one: set its
/// heap's, [`set_heap`]).
pub(crate) fn set_resource(device: &ID3D12Device, resource: &ID3D12Resource, priority: Priority) {
    if !enabled() || !SUPPORTED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(pageable) = resource.cast::<ID3D12Pageable>() {
        set_pageable(device, &pageable, priority);
    }
}

/// Sets the priority of a heap, for every resource placed in it.
pub(crate) fn set_heap(device: &ID3D12Device, heap: &ID3D12Heap, priority: Priority) {
    if !enabled() || !SUPPORTED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(pageable) = heap.cast::<ID3D12Pageable>() {
        set_pageable(device, &pageable, priority);
    }
}

fn set_pageable(device: &ID3D12Device, pageable: &ID3D12Pageable, priority: Priority) {
    let Ok(device1) = device.cast::<ID3D12Device1>() else {
        if SUPPORTED.swap(false, Ordering::Relaxed) {
            tracing::info!("residency: no ID3D12Device1; the default priorities stay");
        }
        return;
    };
    let objects = [Some(pageable.clone())];
    let priorities = [priority.raw()];
    // SAFETY: one live object and one priority, as the counts say.
    match unsafe { device1.SetResidencyPriority(1, objects.as_ptr(), priorities.as_ptr()) } {
        Ok(()) => {}
        Err(e) if e.code() == E_NOTIMPL || e.code() == E_NOINTERFACE => {
            if SUPPORTED.swap(false, Ordering::Relaxed) {
                tracing::info!(error = %e, "residency: SetResidencyPriority not supported; the default priorities stay");
            }
        }
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                tracing::debug!(error = %e, ?priority, "residency: SetResidencyPriority failed (said once)");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Priority, alias_pool_on, flag_on, for_texture_flags};
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESIDENCY_PRIORITY_MAXIMUM, D3D12_RESIDENCY_PRIORITY_MINIMUM, D3D12_RESIDENCY_PRIORITY_NORMAL,
    };

    #[test]
    fn on_unless_turned_off() {
        assert!(flag_on(None));
        assert!(flag_on(Some("1")));
        assert!(flag_on(Some("")));
        for off in ["0", "off", "OFF", "false", "no", " 0 ", "off\r\n"] {
            assert!(!flag_on(Some(off)), "{off:?}");
        }
    }

    #[test]
    fn alias_pool_on_by_default_and_under_the_priorities_switch() {
        assert!(alias_pool_on(true, None));
        assert!(alias_pool_on(true, Some("1")));
        assert!(!alias_pool_on(true, Some("0")));
        assert!(!alias_pool_on(true, Some("off")));
        // VICITY_RESIDENCY_PRIORITY=0 turns it off whatever its own switch says.
        assert!(!alias_pool_on(false, None));
        assert!(!alias_pool_on(false, Some("1")));
    }

    #[test]
    fn tiers_in_order_within_the_guaranteed_range() {
        let [min, low, normal, elevated, critical, max] = [
            D3D12_RESIDENCY_PRIORITY_MINIMUM,
            Priority::Low.raw(),
            D3D12_RESIDENCY_PRIORITY_NORMAL,
            Priority::Elevated.raw(),
            Priority::Critical.raw(),
            D3D12_RESIDENCY_PRIORITY_MAXIMUM,
        ]
        .map(|p| p.0 as u32);
        assert!(min < low && low < normal && normal < elevated && elevated < critical && critical < max);
    }

    #[test]
    fn texture_tiers() {
        assert_eq!(for_texture_flags(0), None);
        assert_eq!(for_texture_flags(0x8), None);
        assert_eq!(for_texture_flags(0x1), Some(Priority::Critical));
        assert_eq!(for_texture_flags(0x2 | 0x4), Some(Priority::Critical));
        assert_eq!(for_texture_flags(0x4), Some(Priority::Elevated));
    }
}
