//! The states textures are in, as lists that ran left them: from the
//! barriers, the copies that promote a texture out of the common state, and
//! the decay at the end of a submission. Buffers are in the common state
//! between submissions, always, and are not kept here.
//!
//! A texture made in a layout (`CreateCommittedResource3`,
//! `CreatePlacedResource2`) is followed by layouts instead: enhanced texture
//! barriers set them, copies promote nothing and nothing decays.

use std::collections::HashMap;

use super::wire::{ALL, Barrier, Cmd, Group, Loc};
use windows::Win32::Graphics::Direct3D12::D3D12_TEXTURE_BARRIER_FLAG_DISCARD;

pub const COMMON: u32 = 0;
pub const RENDER_TARGET: u32 = 0x4;
pub const UNORDERED_ACCESS: u32 = 0x8;
pub const DEPTH_WRITE: u32 = 0x10;
pub const COPY_DEST: u32 = 0x400;
pub const COPY_SOURCE: u32 = 0x800;
pub const RESOLVE_DEST: u32 = 0x1000;

/// `D3D12_BARRIER_LAYOUT` values, as the states of a texture made in a
/// layout.
pub mod layout {
    pub const UNDEFINED: u32 = u32::MAX;
    pub const COMMON: u32 = 0;
    pub const GENERIC_READ: u32 = 1;
    pub const RENDER_TARGET: u32 = 2;
    pub const UNORDERED_ACCESS: u32 = 3;
    pub const DEPTH_STENCIL_WRITE: u32 = 4;
    pub const COPY_SOURCE: u32 = 7;
    pub const COPY_DEST: u32 = 8;
    pub const RESOLVE_DEST: u32 = 10;
    pub const DIRECT_QUEUE_COMMON: u32 = 18;
    pub const DIRECT_QUEUE_GENERIC_READ: u32 = 19;
    pub const DIRECT_QUEUE_UNORDERED_ACCESS: u32 = 20;
    pub const DIRECT_QUEUE_COPY_SOURCE: u32 = 22;
    pub const DIRECT_QUEUE_COPY_DEST: u32 = 23;
}

/// Whether a texture in `s` can be copied from as it is.
pub fn readable(layouts: bool, s: u32) -> bool {
    if layouts {
        use layout::*;
        matches!(
            s,
            COMMON
                | GENERIC_READ
                | COPY_SOURCE
                | DIRECT_QUEUE_COMMON
                | DIRECT_QUEUE_GENERIC_READ
                | DIRECT_QUEUE_COPY_SOURCE
        )
    } else {
        s == COMMON || s & COPY_SOURCE != 0
    }
}

/// The state (or layout) a texture is copied from in.
pub fn copy_source(layouts: bool) -> u32 {
    if layouts {
        layout::COPY_SOURCE
    } else {
        COPY_SOURCE
    }
}

/// The state (or layout) a texture is copied to in.
pub fn copy_dest(layouts: bool) -> u32 {
    if layouts {
        layout::COPY_DEST
    } else {
        COPY_DEST
    }
}

/// Whether a texture in `s` may be written by the card.
pub fn writes(layouts: bool, s: u32) -> bool {
    if layouts {
        use layout::*;
        matches!(
            s,
            COMMON
                | RENDER_TARGET
                | UNORDERED_ACCESS
                | DEPTH_STENCIL_WRITE
                | COPY_DEST
                | RESOLVE_DEST
                | DIRECT_QUEUE_COMMON
                | DIRECT_QUEUE_UNORDERED_ACCESS
                | DIRECT_QUEUE_COPY_DEST
        )
    } else {
        s & (RENDER_TARGET | UNORDERED_ACCESS | DEPTH_WRITE | COPY_DEST | RESOLVE_DEST) != 0
    }
}

/// A change of state a list makes, to apply when it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub res: u32,
    pub sub: u32,
    pub after: u32,
    /// A copy into it: it is in the copy-destination state afterwards if it
    /// was in the common state, else as it was.
    pub promoted: bool,
    /// An aliasing barrier made it the one in use.
    pub alias: bool,
    /// An enhanced texture barrier's subresources
    /// (`D3D12_BARRIER_SUBRESOURCE_RANGE`): `after` is a layout.
    pub range: Option<[u32; 6]>,
}

impl Change {
    pub fn set(res: u32, sub: u32, after: u32) -> Change {
        Change {
            res,
            sub,
            after,
            promoted: false,
            alias: false,
            range: None,
        }
    }
}

#[derive(Clone, Debug)]
struct One {
    subs: u32,
    /// Mips and array slices (planes are the rest of `subs`).
    shape: [u32; 2],
    /// Decays to the common state after each submission.
    decays: bool,
    /// Followed by layouts.
    layouts: bool,
    all: u32,
    each: Vec<u32>,
}

impl One {
    fn set(&mut self, sub: u32, new: impl Fn(u32) -> u32) {
        if sub == ALL || self.subs == 1 {
            self.all = new(self.all);
            if self.each.is_empty() {
                return;
            }
            let mut each = std::mem::take(&mut self.each);
            each.iter_mut().for_each(|s| *s = new(*s));
            self.each = each;
            self.join();
        } else if sub < self.subs {
            if self.each.is_empty() {
                self.each = vec![self.all; self.subs as usize];
            }
            let s = &mut self.each[sub as usize];
            *s = new(*s);
            self.join();
        }
    }

    /// Equal states are one again.
    fn join(&mut self) {
        if let Some(&first) = self.each.first()
            && self.each.iter().all(|s| *s == first)
        {
            self.all = first;
            self.each.clear();
        }
    }

    /// The subresources a barrier's range names, at most all there are.
    fn range(&self, r: [u32; 6]) -> Vec<u32> {
        let [first, mips, first_array, arrays, first_plane, planes] = r;
        if mips == 0 {
            return vec![first];
        }
        let [all_mips, all_arrays] = self.shape;
        let all_planes = self.subs / (all_mips * all_arrays).max(1);
        let span = |from: u32, n: u32, most: u32| from.min(most)..from.saturating_add(n).min(most);
        let mut out = Vec::new();
        for plane in span(first_plane, planes, all_planes) {
            for array in span(first_array, arrays, all_arrays) {
                for mip in span(first, mips, all_mips) {
                    out.push(mip + array * all_mips + plane * all_mips * all_arrays);
                }
            }
        }
        out
    }
}

/// The states of textures, by id.
#[derive(Clone, Debug, Default)]
pub struct States {
    map: HashMap<u32, One>,
    touched: Vec<u32>,
    /// When a placed resource was last the one in use (made, or named by an
    /// aliasing barrier), by id; higher is later.
    pub used: HashMap<u32, u64>,
    clock: u64,
}

impl States {
    /// A texture of `subs` subresources starts in `state`.
    pub fn add(&mut self, res: u32, subs: u32, state: u32, decays: bool) {
        let one = One {
            subs: subs.max(1),
            shape: [subs.max(1), 1],
            decays,
            layouts: false,
            all: state,
            each: Vec::new(),
        };
        self.map.insert(res, one);
    }

    /// A texture made in a layout, of `[mips, array slices, planes]`, starts
    /// in `layout`.
    pub fn add_layouts(&mut self, res: u32, shape: [u32; 3], layout: u32) {
        let [mips, arrays, planes] = shape.map(|n| n.max(1));
        let subs = mips.saturating_mul(arrays).saturating_mul(planes);
        let one = One {
            subs,
            shape: [mips, arrays],
            decays: false,
            layouts: true,
            all: layout,
            each: Vec::new(),
        };
        self.map.insert(res, one);
    }

    /// A placed resource is the one in use now.
    pub fn in_use(&mut self, res: u32) {
        self.clock += 1;
        self.used.insert(res, self.clock);
    }

    pub fn remove(&mut self, res: u32) {
        self.map.remove(&res);
        self.used.remove(&res);
    }

    /// One state, or one for each subresource.
    pub fn get(&self, res: u32) -> Option<Vec<u32>> {
        let one = self.map.get(&res)?;
        Some(if one.each.is_empty() {
            vec![one.all]
        } else {
            one.each.clone()
        })
    }

    /// Applies a change; false if it is of the other kind than the texture
    /// is followed by (a legacy transition of a texture made in a layout, or
    /// the other way round), which is not followed.
    pub fn change(&mut self, c: &Change) -> bool {
        if c.alias {
            self.in_use(c.res);
            return true;
        }
        let Some(one) = self.map.get_mut(&c.res) else {
            return true;
        };
        if one.layouts != c.range.is_some() {
            // A copy promotes nothing out of a layout.
            return c.promoted;
        }
        let after = c.after;
        match c.range {
            Some(r) => {
                for sub in one.range(r) {
                    one.set(sub, |_| after);
                }
            }
            None if c.promoted => one.set(c.sub, |old| if old == COMMON { COPY_DEST } else { old }),
            None => one.set(c.sub, |_| after),
        }
        if one.decays {
            self.touched.push(c.res);
        }
        true
    }

    /// The end of a submission (one `ExecuteCommandLists`).
    pub fn decay(&mut self) {
        for res in std::mem::take(&mut self.touched) {
            if let Some(one) = self.map.get_mut(&res) {
                one.all = COMMON;
                one.each.clear();
            }
        }
    }
}

/// The changes a command makes.
pub fn changes(cmd: &Cmd, out: &mut Vec<Change>) {
    let promoted = |res, sub| Change {
        promoted: true,
        ..Change::set(res, sub, COPY_DEST)
    };
    match cmd {
        Cmd::Barriers { all } => {
            for b in all {
                match *b {
                    // The first half of a split barrier changes nothing yet.
                    Barrier::Transition {
                        flags,
                        res,
                        sub,
                        after,
                        ..
                    } if flags & 1 == 0 => {
                        out.push(Change::set(res, sub, after as u32));
                    }
                    Barrier::Alias { after, .. } if after != 0 => {
                        out.push(Change {
                            alias: true,
                            ..Change::set(after, ALL, 0)
                        });
                    }
                    _ => {}
                }
            }
        }
        Cmd::Enhanced { all } => {
            for g in all {
                if let Group::Texture {
                    layout,
                    res,
                    range,
                    flags,
                    ..
                } = *g
                {
                    // A texture taken out of the undefined layout, or
                    // discarded, is the one in use in memory it shares.
                    let discard = flags & D3D12_TEXTURE_BARRIER_FLAG_DISCARD.0 != 0;
                    if layout[0] as u32 == layout::UNDEFINED || discard {
                        out.push(Change {
                            alias: true,
                            ..Change::set(res, ALL, 0)
                        });
                    }
                    if layout[0] != layout[1] {
                        out.push(Change {
                            range: Some(range),
                            ..Change::set(res, ALL, layout[1] as u32)
                        });
                    }
                }
            }
        }

        Cmd::CopyTexture {
            dst: Loc::Sub { res, sub },
            ..
        } => out.push(promoted(*res, *sub)),
        Cmd::CopyResource { dst, .. } => out.push(promoted(*dst, ALL)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;

    #[test]
    fn layouts_are_d3d12s() {
        use layout::*;
        for (ours, theirs) in [
            (UNDEFINED, D3D12_BARRIER_LAYOUT_UNDEFINED),
            (COMMON, D3D12_BARRIER_LAYOUT_COMMON),
            (GENERIC_READ, D3D12_BARRIER_LAYOUT_GENERIC_READ),
            (RENDER_TARGET, D3D12_BARRIER_LAYOUT_RENDER_TARGET),
            (UNORDERED_ACCESS, D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS),
            (
                DEPTH_STENCIL_WRITE,
                D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE,
            ),
            (COPY_SOURCE, D3D12_BARRIER_LAYOUT_COPY_SOURCE),
            (COPY_DEST, D3D12_BARRIER_LAYOUT_COPY_DEST),
            (RESOLVE_DEST, D3D12_BARRIER_LAYOUT_RESOLVE_DEST),
            (
                DIRECT_QUEUE_COMMON,
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON,
            ),
            (
                DIRECT_QUEUE_GENERIC_READ,
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ,
            ),
            (
                DIRECT_QUEUE_UNORDERED_ACCESS,
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_UNORDERED_ACCESS,
            ),
            (
                DIRECT_QUEUE_COPY_SOURCE,
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_SOURCE,
            ),
            (
                DIRECT_QUEUE_COPY_DEST,
                D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_DEST,
            ),
        ] {
            assert_eq!(ours, theirs.0 as u32);
        }
        for (ours, theirs) in [
            (RENDER_TARGET_STATE, D3D12_RESOURCE_STATE_RENDER_TARGET),
            (
                super::UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            ),
            (DEPTH_WRITE, D3D12_RESOURCE_STATE_DEPTH_WRITE),
            (super::COPY_DEST, D3D12_RESOURCE_STATE_COPY_DEST),
            (super::COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_SOURCE),
            (super::RESOLVE_DEST, D3D12_RESOURCE_STATE_RESOLVE_DEST),
        ] {
            assert_eq!(ours, theirs.0 as u32);
        }
    }
    const RENDER_TARGET_STATE: u32 = super::RENDER_TARGET;

    #[test]
    fn states_are_followed() {
        let mut s = States::default();
        s.add(1, 4, COPY_DEST, false);
        s.add(2, 1, COMMON, false);
        s.add(3, 2, COMMON, true);
        assert_eq!(s.get(1), Some(vec![COPY_DEST]));
        s.change(&Change::set(1, 2, 0x80));
        assert_eq!(s.get(1), Some(vec![COPY_DEST, COPY_DEST, 0x80, COPY_DEST]));
        for sub in [0, 1, 3] {
            s.change(&Change::set(1, sub, 0x80));
        }
        assert_eq!(s.get(1), Some(vec![0x80]), "equal states are one again");
        // A copy into a texture in the common state leaves it a copy
        // destination; one into a texture in another state changes nothing.
        let copy = |res| Change {
            promoted: true,
            ..Change::set(res, ALL, COPY_DEST)
        };
        s.change(&copy(2));
        s.change(&copy(1));
        s.decay();
        assert_eq!(s.get(2), Some(vec![COPY_DEST]));
        assert_eq!(s.get(1), Some(vec![0x80]));
        // Simultaneous access decays.
        s.change(&Change::set(3, 1, UNORDERED_ACCESS));
        assert_eq!(s.get(3), Some(vec![COMMON, UNORDERED_ACCESS]));
        s.decay();
        assert_eq!(s.get(3), Some(vec![COMMON]));
        s.remove(3);
        assert_eq!(s.get(3), None);
    }

    #[test]
    fn layouts_are_followed() {
        let mut s = States::default();
        // Three mips, two slices, one plane.
        s.add_layouts(1, [3, 2, 1], layout::COMMON);
        let barrier = |range| Change {
            range: Some(range),
            ..Change::set(1, ALL, layout::RENDER_TARGET)
        };
        // Mip 1 of slice 1: subresource 4.
        assert!(s.change(&barrier([1, 1, 1, 1, 0, 1])));
        assert_eq!(s.get(1), Some(vec![0, 0, 0, 0, layout::RENDER_TARGET, 0]));
        // By index (no mips counted), then everything.
        s.change(&barrier([0, 0, 0, 0, 0, 0]));
        assert_eq!(s.get(1).unwrap()[0], layout::RENDER_TARGET);
        s.change(&Change {
            after: layout::COPY_DEST,
            ..barrier([ALL, 0, 0, 0, 0, 0])
        });
        assert_eq!(s.get(1), Some(vec![layout::COPY_DEST]));
        // Ranges past the texture's end stop at it.
        s.change(&Change {
            after: layout::GENERIC_READ,
            ..barrier([2, u32::MAX, 1, u32::MAX, 0, u32::MAX])
        });
        assert_eq!(s.get(1), Some(vec![8, 8, 8, 8, 8, layout::GENERIC_READ]));
        // Copies promote nothing, nothing decays; legacy transitions are not
        // followed (and said to be not).
        assert!(s.change(&Change {
            promoted: true,
            ..Change::set(1, ALL, COPY_DEST)
        }));
        assert!(!s.change(&Change::set(1, ALL, COPY_SOURCE)));
        s.decay();
        assert_eq!(s.get(1), Some(vec![8, 8, 8, 8, 8, layout::GENERIC_READ]));
        s.add(2, 1, COMMON, false);
        assert!(!s.change(&Change {
            range: Some([0; 6]),
            ..Change::set(2, ALL, 3)
        }));
        assert_eq!(s.get(2), Some(vec![COMMON]));
    }

    #[test]
    fn commands_change_states() {
        let mut out = Vec::new();
        let t = |flags| Barrier::Transition {
            flags,
            res: 1,
            sub: 0,
            before: 4,
            after: 8,
        };
        changes(
            &Cmd::Barriers {
                all: vec![
                    t(1),
                    t(2),
                    Barrier::Alias {
                        flags: 0,
                        before: 3,
                        after: 4,
                    },
                    Barrier::Uav { flags: 0, res: 1 },
                ],
            },
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], Change::set(1, 0, 8));
        assert!(out[1].alias && out[1].res == 4);
        out.clear();
        let texture = |before, after| Group::Texture {
            sync: [0; 2],
            access: [0; 2],
            layout: [before, after],
            res: 5,
            range: [0, 1, 0, 1, 0, 1],
            flags: 0,
        };
        changes(
            &Cmd::Enhanced {
                all: vec![
                    Group::Global {
                        sync: [0; 2],
                        access: [0; 2],
                    },
                    texture(1, 1),
                    texture(-1, 3),
                ],
            },
            &mut out,
        );
        // Out of the undefined layout: the texture is the one in use too.
        assert_eq!(
            out,
            [
                Change {
                    alias: true,
                    ..Change::set(5, ALL, 0)
                },
                Change {
                    range: Some([0, 1, 0, 1, 0, 1]),
                    ..Change::set(5, ALL, 3)
                }
            ]
        );
    }

    #[test]
    fn what_can_be_copied_and_written() {
        assert!(
            readable(false, COMMON)
                && readable(false, COPY_SOURCE | 0x40)
                && !readable(false, RENDER_TARGET)
        );
        assert!(
            readable(true, layout::GENERIC_READ)
                && !readable(true, layout::RENDER_TARGET)
                && !readable(true, layout::UNDEFINED)
        );
        assert!(writes(true, layout::UNORDERED_ACCESS) && !writes(true, layout::GENERIC_READ));
        assert!(writes(false, UNORDERED_ACCESS) && !writes(false, COPY_SOURCE));
        assert_eq!(
            (copy_source(true), copy_dest(false)),
            (layout::COPY_SOURCE, COPY_DEST)
        );
    }
}
