//! The AMD workarounds whose default follows the host (`lower::OnHosts`): which hosts take
//! each by default, and what the translation emits with each one's switch on and off.

use super::bitcode::{Attr, Term};
use super::lower::{
    self, AmdFix, COHERENT_VIEWS_HOSTS, HEAP_FIRST_LANE_HOSTS, NO_LIVE_QUADS_HOSTS, OnHosts,
    with_amd_fix,
};
use super::shader::{self, Shader};
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use crate::{io, ir, resource, structure};

/// Hosts by (AMD, RDNA 2, under Wine). RDNA 3 and 4 are AMD cards that are not RDNA 2.
const NVIDIA: (bool, bool, bool) = (false, false, false);
const RDNA2: (bool, bool, bool) = (true, true, false);
const RDNA3_OR_4: (bool, bool, bool) = (true, false, false);
const RDNA2_WINE: (bool, bool, bool) = (true, true, true);
const RDNA3_OR_4_WINE: (bool, bool, bool) = (true, false, true);

fn takes(hosts: OnHosts, (amd, rdna2, wine): (bool, bool, bool)) -> bool {
    hosts.takes(amd, rdna2, wine)
}

#[test]
fn the_host_kinds_take_the_hosts_they_name() {
    let all = [NVIDIA, RDNA2, RDNA3_OR_4, RDNA2_WINE, RDNA3_OR_4_WINE];
    let table = [
        (OnHosts::NoHost, [false, false, false, false, false]),
        (OnHosts::Rdna2, [false, true, false, true, false]),
        (OnHosts::Amd, [false, true, true, true, true]),
        (OnHosts::AmdOutsideWine, [false, true, true, false, false]),
    ];
    for (hosts, want) in table {
        for (host, want) in all.into_iter().zip(want) {
            assert_eq!(takes(hosts, host), want, "{hosts:?} {host:?}");
        }
    }
}

#[test]
fn every_amd_card_takes_the_workarounds_by_default_and_nvidia_none() {
    for hosts in [
        HEAP_FIRST_LANE_HOSTS,
        NO_LIVE_QUADS_HOSTS,
        COHERENT_VIEWS_HOSTS,
    ] {
        assert!(!takes(hosts, NVIDIA), "{hosts:?}");
        assert!(takes(hosts, RDNA2), "{hosts:?}");
        assert!(takes(hosts, RDNA3_OR_4), "{hosts:?}");
    }
    // Under Wine: the heap index as before (an RDNA 2 card had it); not the kill's form (Mesa's
    // compiler runs the other form, and this one gave rainbow glass there) nor the coherent
    // views (RADV needs more than the mark there, which is not ported).
    assert!(
        takes(HEAP_FIRST_LANE_HOSTS, RDNA2_WINE) && takes(HEAP_FIRST_LANE_HOSTS, RDNA3_OR_4_WINE)
    );
    for hosts in [NO_LIVE_QUADS_HOSTS, COHERENT_VIEWS_HOSTS] {
        assert!(
            !takes(hosts, RDNA2_WINE) && !takes(hosts, RDNA3_OR_4_WINE),
            "{hosts:?}"
        );
    }
}

/// A program (pixel when `pixel`) that makes a view handle from the heap with an index read
/// from its user data (neither constant nor marked non-uniform): its container and the
/// `dx.op` calls it emitted.
fn heap_view(pixel: bool) -> (Vec<u8>, Vec<String>) {
    shader::take_emitted();
    let mut s = Shader::new(pixel);
    if !pixel {
        s.threads = Some([64, 1, 1]);
    }
    let b = s.entry;
    let h = s.user_data_handle();
    s.user_data = 1;
    let row = s.m.i32(0);
    let r = s.op(
        b,
        "cbufferLoadLegacy.i32",
        Attr::ReadOnly,
        s.t.cbuf_ret,
        59,
        &[h, row],
    );
    let index = s.m.extract(b, r, 0);
    // (a raw buffer SRV)
    let _ = s.heap_handle(b, index, false, false, (11, 0));
    s.m.terminate(b, Term::Ret);
    let dxil = s.finish();
    (dxil, shader::take_emitted().0)
}

fn reads_first_lane(names: &[String]) -> bool {
    names.iter().any(|n| n == "waveReadLaneFirst.i32")
}

#[test]
fn heap_first_lane_on_reads_a_pixel_programs_heap_index_from_the_first_lane() {
    let (on, names) = with_amd_fix(AmdFix::HeapFirstLane, true, || heap_view(true));
    assert!(reads_first_lane(&names), "{names:?}");
    let (off, names) = with_amd_fix(AmdFix::HeapFirstLane, false, || heap_view(true));
    assert!(!reads_first_lane(&names), "{names:?}");
    assert_ne!(on, off);
}

#[test]
fn heap_first_lane_leaves_a_compute_programs_heap_index_as_it_is_either_way() {
    let (on, names) = with_amd_fix(AmdFix::HeapFirstLane, true, || heap_view(false));
    assert!(!reads_first_lane(&names), "{names:?}");
    let (off, _) = with_amd_fix(AmdFix::HeapFirstLane, false, || heap_view(false));
    assert_eq!(on, off);
}

const S_ENDPGM: u32 = 0xBF81_0000;
const S_BARRIER: u32 = 0xBF8A_0000;
const EXEC_LO: u8 = 126;
const VCC_LO: u8 = 106;

const fn sop1(op: u8, sdst: u8, ssrc0: u8) -> u32 {
    0xBE80_0000 | (sdst as u32) << 16 | (op as u32) << 8 | ssrc0 as u32
}

const fn sop2(op: u8, sdst: u8, ssrc0: u8, ssrc1: u8) -> u32 {
    0x8000_0000 | (op as u32) << 23 | (sdst as u32) << 16 | (ssrc1 as u32) << 8 | ssrc0 as u32
}

const fn sopp(op: u8, simm16: u16) -> u32 {
    0xBF80_0000 | (op as u32) << 16 | simm16 as u32
}

const fn vop1(op: u8, vdst: u8, src0: u16) -> u32 {
    0x7E00_0000 | (vdst as u32) << 17 | (op as u32) << 9 | (src0 as u32 & 0x1FF)
}

const fn vopc(op: u8, src0: u16, vsrc1: u8) -> u32 {
    0x7C00_0000 | (op as u32) << 17 | (vsrc1 as u32) << 9 | (src0 as u32 & 0x1FF)
}

const fn s_load_dwordx4(dst: u8, base: u8) -> [u32; 2] {
    [
        0x3D << 26 | 0x02 << 18 | (dst as u32) << 6 | (base as u32 >> 1),
        125 << 25,
    ]
}

/// A MUBUF access of one dword at `byte_off`, without an address VGPR (`op`: 0x0c load,
/// 0x1c store).
const fn mubuf(op: u8, vdata: u8, srsrc: u8, byte_off: u16) -> [u32; 2] {
    [
        0x38 << 26 | (op as u32) << 18 | (byte_off as u32 & 0xFFF),
        0x80 << 24 | ((srsrc as u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8,
    ]
}

/// The program of `native` lowered, its structure made as [`super::translate_built`] makes it
/// first ([`super::leaves_at_kills`]): the `dx.op` calls and handle properties it emitted.
fn lowered(native: &NativeProgram) -> (Vec<String>, Vec<(u32, u32)>) {
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let lower = || {
        let st = structure::structure(&p).expect("structure");
        let res =
            resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let io = io::raise(&p, native).expect("io::raise");
        lower::lower(&lower::Parts {
            native,
            p: &p,
            st: &st,
            io: &io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("lower")
    };
    shader::take_emitted();
    if super::leaves_at_kills(native.stage) {
        structure::without_live_quads(lower);
    } else {
        lower();
    }
    shader::take_emitted()
}

/// A pixel program with a kill whose live lanes go on in whole-quad mode, as the console's
/// compiler writes it: the live mask cleared where a compare holds (1.0 past 0, so every lane
/// is killed; the program reads no input, so it needs no signature), a branch out when no lane
/// is left (SCC of that clear), then `s_wqm` of the mask into EXEC.
fn killing_pixel_program() -> NativeProgram {
    let code = [
        sop1(0x03, 0, EXEC_LO),          // s_mov_b32 s0, exec_lo
        vop1(0x01, 0, 242),              // v_mov_b32 v0, 1.0
        vopc(0x01, 128, 0),              // v_cmp_lt_f32 vcc, 0, v0
        sop2(0x14, 0, 0, VCC_LO),        // s_andn2_b32 s0, s0, vcc_lo
        sopp(0x04, 2),                   // s_cbranch_scc0 (past the next two)
        sop1(0x09, EXEC_LO, 0),          // s_wqm_b32 exec_lo, s0
        sop2(0x0e, EXEC_LO, EXEC_LO, 0), // s_and_b32 exec_lo, exec_lo, s0
        S_ENDPGM,
    ];
    NativeProgram {
        stage: HwStage::Ps,
        wave64: false,
        vgprs: 4,
        layout: Vec::new(),
        used: Vec::new(),
        // (kills on)
        io: StageIo::Ps {
            inputs: Vec::new(),
            input_addr: 0,
            db_shader_control: 1 << 6,
            patches: Vec::new(),
        },
        code: code.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

/// Whether the lowering asked the quad for its live lanes at the kill (`Lower::quad_live`).
fn asks_the_quad(names: &[String]) -> bool {
    names.iter().any(|n| n == "isHelperLane.i1") && names.iter().any(|n| n == "quadReadLaneAt.i32")
}

/// The `dx.op` calls [`super::translate_built`] emitted for `native`, in the container of no
/// parts (no rules by hash apply to it); `None` when it did not translate.
fn translated(native: &NativeProgram) -> Option<Vec<String>> {
    let mut header = b"DXBC".to_vec();
    header.extend([0; 16]);
    header.extend([1, 0, 0, 0]);
    header.extend(32u32.to_le_bytes());
    header.extend(0u32.to_le_bytes());
    let c = crate::Container::parse(&header).expect("container");
    let p = crate::spill::build(native).expect("spill::build");
    shader::take_emitted();
    let r = super::translate_built(&c, native, &p);
    assert_eq!(super::live_quads_fell_back(), None);
    let names = shader::take_emitted().0;
    r.ok().map(|_| names)
}

#[test]
fn translate_built_takes_the_form_no_live_quads_says() {
    let native = killing_pixel_program();
    let off = with_amd_fix(AmdFix::NoLiveQuads, false, || translated(&native));
    let on = with_amd_fix(AmdFix::NoLiveQuads, true, || translated(&native));
    let (Some(off), Some(on)) = (off, on) else {
        panic!("the program did not translate")
    };
    assert!(asks_the_quad(&off), "{off:?}");
    assert!(
        !on.iter()
            .any(|n| n == "isHelperLane.i1" || n == "quadReadLaneAt.i32"),
        "{on:?}"
    );
}

#[test]
fn the_program_has_a_kill_that_goes_on_with_its_quad() {
    let native = killing_pixel_program();
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    assert!(!structure::live_quad_sources(&p).is_empty());
}

#[test]
fn no_live_quads_off_asks_the_quad_at_the_kill() {
    let native = killing_pixel_program();
    let (names, _) = with_amd_fix(AmdFix::NoLiveQuads, false, || lowered(&native));
    assert!(asks_the_quad(&names), "{names:?}");
}

#[test]
fn no_live_quads_on_has_killed_lanes_leave_at_the_kill() {
    let native = killing_pixel_program();
    let (names, _) = with_amd_fix(AmdFix::NoLiveQuads, true, || lowered(&native));
    assert!(
        !names
            .iter()
            .any(|n| n == "isHelperLane.i1" || n == "quadReadLaneAt.i32"),
        "{names:?}"
    );
}

/// A compute program of 64 threads that writes a view, meets at a group barrier (when
/// `barrier`), reads the view and writes what it read.
fn sharing_compute_program(barrier: bool) -> NativeProgram {
    let mut words = vec![sop1(0x03, 5, 0x80)]; // s_mov_b32 s5, 0
    words.extend(s_load_dwordx4(8, 4)); // the view's descriptor, s[8:11]
    words.extend(mubuf(0x1c, 0, 8, 0)); // buffer_store_dword v0, s[8:11] offset 0
    if barrier {
        words.push(S_BARRIER);
    }
    words.extend(mubuf(0x0c, 1, 8, 4)); // buffer_load_dword v1, s[8:11] offset 4
    words.extend(mubuf(0x1c, 1, 8, 8)); // buffer_store_dword v1, s[8:11] offset 8
    words.push(S_ENDPGM);
    NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 4,
        layout: vec![RootParam {
            root: RootType::Table,
            table_offset_dwords: 0,
            sgprs: 1,
            base_register: 0,
            user_data: 4,
            slot: 0,
        }],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 4,
            slot: 0,
        }],
        io: StageIo::Cs(ComputeIo {
            rsrc2: 7 << 1,
            threads: [64, 1, 1],
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

/// The handle properties of the program's UAVs (bit 12), and whether every one is globally
/// coherent (bit 14).
fn coherent_uavs(props: &[(u32, u32)]) -> bool {
    let uavs: Vec<_> = props.iter().filter(|p| p.0 & 0x1000 != 0).collect();
    assert!(!uavs.is_empty(), "{props:x?}");
    let coherent = uavs.iter().filter(|p| p.0 & 0x4000 != 0).count();
    assert!(coherent == 0 || coherent == uavs.len(), "{props:x?}");
    coherent != 0
}

#[test]
fn coherent_views_on_makes_the_uavs_of_a_program_sharing_across_a_barrier_globally_coherent() {
    let native = sharing_compute_program(true);
    let (_, props) = with_amd_fix(AmdFix::CoherentViews, true, || lowered(&native));
    assert!(coherent_uavs(&props));
    let (_, props) = with_amd_fix(AmdFix::CoherentViews, false, || lowered(&native));
    assert!(!coherent_uavs(&props));
}

#[test]
fn coherent_views_leaves_a_program_without_a_barrier_as_it_is() {
    let native = sharing_compute_program(false);
    let (_, props) = with_amd_fix(AmdFix::CoherentViews, true, || lowered(&native));
    assert!(!coherent_uavs(&props));
}
