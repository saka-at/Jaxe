//! Frame generation from the title's motion vectors and depth, by the layer
//! itself: the third of [`crate::dlssfg`]'s generators (`mv`), beside
//! NVIDIA's and AMD's. It needs neither vendor's runtime, so it runs on any
//! card. Experimental: offered at 2x only ([`MOST`]), and never chosen
//! unless named (`VICITY_FRAME_GENERATOR=mv`).
//!
//! Ported from the `mvfg` generator of larp and Darner (forks of this
//! layer, GPL-3.0-or-later), which ported it from a PS5 frame generator of
//! the same title. Its rules were tuned there against real frames
//! (`mvfg.hlsl` says each): B's texels are carried to the time being
//! generated (the nearest wins a place), the gaps that leaves get their
//! motion from a pyramid fill checked against A's own motion, and each
//! pixel of the generated frame is taken from A and B where both see it,
//! from the one that does where only one does, and from the same place in
//! both where the title's motion does not describe what is shown (shading
//! that stays in place on screen, text outside the interface plane).
//!
//! It is given what FSR's generation is given ([`Frame`]: [`crate::dlssfg`]'s
//! copies of the frame's depth and motion vectors, the title's picture, and
//! the picture without its interface where [`crate::hudless`] caught it) and
//! keeps the rest itself: the frame before's picture (and the same without
//! its interface), depth and motion vectors, copied at the end of each
//! generation into textures of its own. Where both frames have a picture
//! without the interface, the frame is generated from those, and B's
//! interface is put back over it, unmoved; else from the pictures as they
//! are. The first frame after a context is made, or after a reset (a scene
//! cut, a frame not generated to), has no frame before: the generated frame
//! is the title's picture.
//!
//! Its passes are recorded on [`crate::dlssfg`]'s list at the title's
//! present, with a root signature, pipelines and a shader-visible heap of
//! their own; [`crate::dlssfg`] shows and paces the frames as it does the
//! other generators'. The shaders are compiled by `D3DCompile` when the
//! first context is made ([`crate::host::compile`], cs_5_1); a failure there
//! makes no context, and [`crate::dlssfg`] says why.
//!
//! `VICITY_MV_FG_OFF`: rules of the shader turned off for comparing, names
//! separated by commas (`nogap`, `noedge`, `noshade`, `nocore`, `noboth`,
//! `nofringe`), and `mvflip` for vectors that point the other way.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::transition;

const SOURCE: &str = include_str!("mvfg.hlsl");

/// The most frames generated to one of the title's: one (2x). The passes
/// generate any number at even steps; more are not offered until they have
/// been judged on screen.
pub(crate) const MOST: u32 = 1;

/// Pyramid levels below the motion vectors' size (7 textures in all).
const LEVELS: usize = 6;

/// Shader resource views in a table: t0-t6.
const SRVS: u32 = 7;

/// Descriptors in one generated frame's table: the views, then u0 (dilated
/// motion), u1 (keys), u2-u8 (the levels), u9 (the output).
const TABLE: u32 = SRVS + 10;

/// Tables in our heap, used as a ring: each lasts until its list has run,
/// far fewer frames than the ring holds.
const TABLES: u32 = 96;

/// The constants' 32-bit values (`Constants` in the shader).
const CONSTANTS: u32 = 20;

/// The passes, by the shader's PASS number.
const CLEAR: usize = 0;
const PREP: usize = 1;
const KEYS: usize = 2;
const SCATTER: usize = 3;
const DOWN: usize = 4;
const UP: usize = 5;
const RESOLVE: usize = 6;
const PASSES: usize = 7;

// The shader's flags.
const F_DEPTH_INVERTED: u32 = 1;
const F_HDR: u32 = 2;
const F_SHOW_B: u32 = 4;
const F_INTERFACE: u32 = 512;

/// The shader's flag bits for the rules named in `list` (`VICITY_MV_FG_OFF`).
fn rules_off(list: &str) -> u32 {
    list.split(',')
        .map(str::trim)
        .map(|name| match name {
            "nogap" => 8,
            "noedge" => 16,
            "noshade" => 32,
            "nocore" => 64,
            "noboth" => 128,
            "mvflip" => 256,
            "nofringe" => 0x8000_0000,
            _ => 0,
        })
        .fold(0, |flags, flag| flags | flag)
}

/// The rules turned off by `VICITY_MV_FG_OFF`, as the shader's flag bits.
fn switches() -> u32 {
    static FLAGS: OnceLock<u32> = OnceLock::new();
    *FLAGS.get_or_init(|| {
        let Ok(list) = std::env::var("VICITY_MV_FG_OFF") else {
            return 0;
        };
        let flags = rules_off(&list);
        if flags != 0 {
            tracing::info!(
                flags = format_args!("{flags:#x}"),
                "MV frame generation: rules off by VICITY_MV_FG_OFF={list}"
            );
        }
        flags
    })
}

/// The times of `count` frames generated between two of the title's, at
/// even steps: 0 is the frame before, 1 this one.
fn times(count: usize) -> impl Iterator<Item = f32> {
    (1..=count).map(move |k| k as f32 / (count + 1) as f32)
}

/// `Constants` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Constants {
    rsz: [u32; 2],
    rsz_a: [u32; 2],
    osz: [u32; 2],
    vscale: [f32; 2],
    vscale_a: [f32; 2],
    t: f32,
    level: u32,
    flags: u32,
    near: f32,
    far: f32,
    pad: u32,
    dsz: [u32; 2],
    dsz_a: [u32; 2],
}
const _: () = assert!(size_of::<Constants>() == CONSTANTS as usize * 4);

/// What one generation is given.
pub(crate) struct Frame<'a> {
    /// Our copies of the frame's depth and motion vectors, in the state of
    /// a shader's read outside the pixel stage, as they are left.
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    /// The title's picture and, if caught, the same without its interface,
    /// in that state too; the generated ones' textures, in the state of
    /// unordered access. Each is left as it was.
    pub picture: &'a ID3D12Resource,
    pub hudless: Option<&'a ID3D12Resource>,
    pub outputs: &'a [ID3D12Resource],
    pub size: [u32; 2],
    pub format: DXGI_FORMAT,
    /// The part of the motion vectors in use and their scale to its pixels;
    /// the part of the depth in use (the same, unless the vectors are at
    /// the output size).
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub depth_size: [u32; 2],
    /// The two plane distances, in the title's order.
    pub planes: [f32; 2],
    pub depth_inverted: bool,
    pub reset: bool,
}

/// The root signature, the pipelines and the heap, made once for the run.
struct Shared {
    root: ID3D12RootSignature,
    pipelines: Vec<ID3D12PipelineState>,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

fn shared(device: &ID3D12Device) -> Result<&'static Shared, String> {
    static SHARED: OnceLock<Result<Shared, String>> = OnceLock::new();
    SHARED
        .get_or_init(|| Shared::new(device))
        .as_ref()
        .map_err(Clone::clone)
}

impl Shared {
    fn new(device: &ID3D12Device) -> Result<Shared, String> {
        // The passes read their half-float textures through unordered
        // access views.
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
        // SAFETY: the structure the feature asks for, of its size.
        unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS,
                (&mut options as *mut D3D12_FEATURE_DATA_D3D12_OPTIONS).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
            )
        }
        .map_err(|e| format!("the card's options could not be read ({e})"))?;
        if !options.TypedUAVLoadAdditionalFormats.as_bool() {
            return Err(
                "the card has no typed loads of half-float unordered access views".to_owned(),
            );
        }
        let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: count,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        let ranges = [
            range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, SRVS, 0),
            range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, TABLE - SRVS, SRVS),
        ];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: the description points at the live parameters, ranges and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation.
        let (root, views) = unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)
                .map_err(|e| format!("its root signature ({e})"))?;
            let blob = blob.ok_or("its root signature (no blob)")?;
            let bytes = std::slice::from_raw_parts(
                blob.GetBufferPointer().cast::<u8>(),
                blob.GetBufferSize(),
            );
            let root: ID3D12RootSignature = device
                .CreateRootSignature(0, bytes)
                .map_err(|e| format!("its root signature ({e})"))?;
            let views: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: TABLE * TABLES,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| format!("its heap ({e})"))?;
            (root, views)
        };
        let started = std::time::Instant::now();
        let mut pipelines = Vec::with_capacity(PASSES);
        for pass in 0..PASSES {
            let code =
                compile_pass(pass).map_err(|e| format!("its pass {pass} did not compile ({e})"))?;
            // SAFETY: the description points at the live code and root
            // signature through the call.
            let pso = unsafe {
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })
            }
            .map_err(|e| format!("its pass {pass}'s pipeline ({e})"))?;
            pipelines.push(pso);
        }
        tracing::info!(
            ms = started.elapsed().as_millis() as u64,
            "MV frame generation: {PASSES} passes compiled"
        );
        // SAFETY: plain queries of a live heap and device.
        unsafe {
            Ok(Shared {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                root,
                pipelines,
                next: AtomicU32::new(0),
            })
        }
    }
}

/// The shader's pass `pass`, compiled.
fn compile_pass(pass: usize) -> windows::core::Result<Vec<u8>> {
    let source = format!("#define PASS {pass}\n{SOURCE}");
    crate::host::compile(
        &source,
        windows::core::s!("main"),
        windows::core::s!("cs_5_1"),
    )
}

/// The frame before: our copies of its picture (and the same without the
/// interface, if it had one), depth and motion vectors, the parts of the
/// latter in use and the vectors' scale; `valid` once a generation has
/// copied them, `bare_valid` once one copied a picture without the
/// interface.
struct History {
    picture: ID3D12Resource,
    bare: Option<ID3D12Resource>,
    depth: Option<ID3D12Resource>,
    vectors: Option<ID3D12Resource>,
    vectors_size: [u32; 2],
    depth_size: [u32; 2],
    vectors_scale: [f32; 2],
    valid: bool,
    bare_valid: bool,
}

/// A frame generation context: for pictures of one size and format, and
/// motion vectors of one size at most.
pub(crate) struct Context {
    size: [u32; 2],
    format: DXGI_FORMAT,
    vectors_size: [u32; 2],
    dilated: ID3D12Resource,
    keys: ID3D12Resource,
    levels: Vec<ID3D12Resource>,
    level_size: Vec<[u32; 2]>,
    history: Mutex<History>,
    /// The card memory it took, in bytes (the copies of the frame before's
    /// depth and motion vectors, made at its first generation, aside).
    pub(crate) memory: u64,
}

// SAFETY: D3D12 objects are free-threaded; the history is behind its lock.
unsafe impl Send for Context {}
// SAFETY: as above.
unsafe impl Sync for Context {}

fn make_resource(
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    what: &str,
) -> Result<ID3D12Resource, String> {
    crate::dlssfg::texture(desc, state).ok_or_else(|| format!("{what} could not be made"))
}

fn texture_desc(
    size: [u32; 2],
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0].max(1)),
        Height: size[1].max(1),
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: flags,
        ..Default::default()
    }
}

/// The sizes of the motion pyramid's levels: `size`, then halves rounded
/// up, [`LEVELS`] of them.
fn level_sizes(size: [u32; 2]) -> Vec<[u32; 2]> {
    std::iter::successors(Some(size), |s| {
        Some([s[0].div_ceil(2).max(1), s[1].div_ceil(2).max(1)])
    })
    .take(LEVELS + 1)
    .collect()
}

/// The state our history copies rest in: a shader's read outside the pixel
/// stage, as the inputs.
const HISTORY_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// A format a shader can read a texture of `format` through: typeless ones
/// by their data. None for typed depth formats, which no shader view reads.
fn read_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    Some(match format {
        DXGI_FORMAT_D32_FLOAT
        | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
        | DXGI_FORMAT_D24_UNORM_S8_UINT
        | DXGI_FORMAT_D16_UNORM => {
            return None;
        }
        DXGI_FORMAT_R32_TYPELESS => DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_R32G8X24_TYPELESS => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
        DXGI_FORMAT_R24G8_TYPELESS => DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        DXGI_FORMAT_R16_TYPELESS => DXGI_FORMAT_R16_UNORM,
        DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R32G32_TYPELESS => DXGI_FORMAT_R32G32_FLOAT,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_TYPELESS => DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        other => other,
    })
}

fn desc_of(r: &ID3D12Resource) -> D3D12_RESOURCE_DESC {
    // SAFETY: a live resource.
    unsafe { r.GetDesc() }
}

/// The part `wanted` of a texture of `desc`, within it.
fn within(wanted: [u32; 2], desc: &D3D12_RESOURCE_DESC) -> [u32; 2] {
    [
        wanted[0].clamp(1, desc.Width.min(u64::from(u32::MAX)) as u32),
        wanted[1].clamp(1, desc.Height.max(1)),
    ]
}

impl Context {
    /// A context for pictures of `size` and `format`, from motion vectors
    /// of `vectors_size` at most.
    pub(crate) fn make(
        size: [u32; 2],
        format: DXGI_FORMAT,
        vectors_size: [u32; 2],
    ) -> Result<Context, String> {
        let host = crate::host::host().ok_or("no host device")?;
        shared(&host.device)?;
        let vectors_size = [vectors_size[0].max(1), vectors_size[1].max(1)];
        let uav = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let state = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let half4 = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let dilated = make_resource(
            &texture_desc(vectors_size, half4, uav),
            state,
            "the dilated motion",
        )?;
        let elements = u64::from(vectors_size[0]) * u64::from(vectors_size[1]);
        let keys_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: elements * 4,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: uav,
            ..Default::default()
        };
        let keys = make_resource(&keys_desc, state, "the scatter keys")?;
        let level_size = level_sizes(vectors_size);
        let levels = level_size
            .iter()
            .map(|&s| make_resource(&texture_desc(s, half4, uav), state, "a motion level"))
            .collect::<Result<Vec<_>, _>>()?;
        let picture = make_resource(
            &texture_desc(size, format, D3D12_RESOURCE_FLAG_NONE),
            HISTORY_REST,
            "the picture before",
        )?;
        let texels: u64 = level_size
            .iter()
            .map(|s| u64::from(s[0]) * u64::from(s[1]))
            .sum();
        let memory =
            8 * (elements + texels) + elements * 4 + 4 * u64::from(size[0]) * u64::from(size[1]);
        Ok(Context {
            size,
            format,
            vectors_size,
            dilated,
            keys,
            levels,
            level_size,
            history: Mutex::new(History {
                picture,
                bare: None,
                depth: None,
                vectors: None,
                vectors_size: [0, 0],
                depth_size: [0, 0],
                vectors_scale: [0.0, 0.0],
                valid: false,
                bare_valid: false,
            }),
            memory,
        })
    }

    /// Records on `list` the generation of `f.outputs.len()` frames between
    /// the frame before and `f`'s picture, at even steps, and keeps `f`'s
    /// as the frame before for the next. Ok: textures of ours it let go of
    /// (the frame before's copies, made again for inputs of another size or
    /// format), which lists recorded before may still name: the caller keeps
    /// them until those have run. Err: what failed (nothing was recorded).
    pub(crate) fn generate(
        &self,
        list: &ID3D12GraphicsCommandList,
        f: &Frame,
    ) -> Result<Vec<ID3D12Resource>, String> {
        let host = crate::host::host().ok_or("no host device")?;
        let device = &host.device;
        let shared = shared(device)?;
        if f.size != self.size
            || f.format != self.format
            || f.vectors_size[0] > self.vectors_size[0]
            || f.vectors_size[1] > self.vectors_size[1]
        {
            return Err(format!(
                "the frame ({}x{} format {}, motion vectors {}x{}) does not fit the context",
                f.size[0], f.size[1], f.format.0, f.vectors_size[0], f.vectors_size[1]
            ));
        }
        let count = f.outputs.len().min(TABLES as usize / 4);
        if count == 0 {
            return Ok(Vec::new());
        }
        let (depth_desc, vectors_desc) = (desc_of(f.depth), desc_of(f.vectors));
        let (Some(depth_format), Some(vectors_format)) = (
            read_format(depth_desc.Format),
            read_format(vectors_desc.Format),
        ) else {
            return Err(format!(
                "the depth (format {}) or motion vectors (format {}) are of a typed depth format, which no shader \
                 view reads",
                depth_desc.Format.0, vectors_desc.Format.0
            ));
        };
        let Some(picture_format) = read_format(f.format) else {
            return Err(format!(
                "the picture's format {} is a depth format",
                f.format.0
            ));
        };
        let vectors_size = within(f.vectors_size, &vectors_desc);
        let depth_size = within(f.depth_size, &depth_desc);
        // The picture without the interface, where it is like the picture.
        let picture_desc = desc_of(f.picture);
        let bare = f.hudless.filter(|h| {
            let d = desc_of(h);
            let fits = (d.Width, d.Height, d.Format) == (picture_desc.Width, picture_desc.Height, picture_desc.Format);
            if !fits {
                static SAID: AtomicBool = AtomicBool::new(false);
                if !SAID.swap(true, Relaxed) {
                    tracing::warn!(
                        picture = format_args!("{}x{} format {}", picture_desc.Width, picture_desc.Height, picture_desc.Format.0),
                        without_interface = format_args!("{}x{} format {}", d.Width, d.Height, d.Format.0),
                        "MV frame generation: the picture without the interface is not like the picture; frames are \
                         generated from the pictures as they are (said once)"
                    );
                }
            }
            fits
        });
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        // Our copies of the frame's depth and motion vectors for the next
        // generation: like the inputs, made again when theirs change.
        let like = |mut d: D3D12_RESOURCE_DESC| {
            d.Alignment = 0;
            d.Flags &= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
            d
        };
        let fits = |ours: &Option<ID3D12Resource>, theirs: &D3D12_RESOURCE_DESC| {
            ours.as_ref().is_some_and(|o| {
                let a = desc_of(o);
                (a.Width, a.Height, a.Format) == (theirs.Width, theirs.Height, theirs.Format)
            })
        };
        if bare.is_some() && history.bare.is_none() {
            history.bare = Some(make_resource(
                &texture_desc(self.size, self.format, D3D12_RESOURCE_FLAG_NONE),
                HISTORY_REST,
                "the picture before without the interface",
            )?);
            history.bare_valid = false;
        }
        // The copies replaced: the list of the last generation may still
        // read and write them.
        let mut replaced = Vec::new();
        if !fits(&history.depth, &depth_desc) || !fits(&history.vectors, &vectors_desc) {
            let depth = make_resource(&like(depth_desc), HISTORY_REST, "the depth before")?;
            let vectors = make_resource(
                &like(vectors_desc),
                HISTORY_REST,
                "the motion vectors before",
            )?;
            replaced.extend(history.depth.replace(depth));
            replaced.extend(history.vectors.replace(vectors));
            history.valid = false;
        }
        let (Some(depth_a), Some(vectors_a)) = (history.depth.clone(), history.vectors.clone())
        else {
            return Err("no copies of the frame before".to_owned());
        };
        let show_b = !history.valid || f.reset;
        // Generated from pictures without the interface where both frames
        // have one; else from the pictures as they are.
        let from_bare = match (bare, &history.bare) {
            (Some(b), Some(a)) if !show_b && history.bare_valid => Some((a.clone(), b)),
            _ => None,
        };
        let mut flags = switches();
        if f.depth_inverted {
            flags |= F_DEPTH_INVERTED;
        }
        if picture_format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            flags |= F_HDR;
        }
        if show_b {
            flags |= F_SHOW_B;
        }
        if from_bare.is_some() {
            flags |= F_INTERFACE;
        }
        let (a_vectors, a_depth, a_scale) = if history.valid {
            (
                history.vectors_size,
                history.depth_size,
                history.vectors_scale,
            )
        } else {
            (vectors_size, depth_size, f.vectors_scale)
        };
        let base = Constants {
            rsz: vectors_size,
            rsz_a: a_vectors,
            osz: f.size,
            vscale: f.vectors_scale,
            vscale_a: a_scale,
            t: 0.5,
            level: 0,
            flags,
            near: f.planes[0],
            far: f.planes[1],
            pad: 0,
            dsz: depth_size,
            dsz_a: a_depth,
        };
        let (frame_a, frame_b) = match &from_bare {
            Some((a, b)) => (a.clone(), (*b).clone()),
            None => (history.picture.clone(), f.picture.clone()),
        };

        // The tables: one per generated frame, alike but for the output.
        let first = shared.next.fetch_add(count as u32, Relaxed);
        let srv =
            |resource: &ID3D12Resource, format: DXGI_FORMAT, at: D3D12_CPU_DESCRIPTOR_HANDLE| {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_SRV {
                            MostDetailedMip: 0,
                            MipLevels: 1,
                            ..Default::default()
                        },
                    },
                };
                // SAFETY: a live resource and a slot of our heap.
                unsafe { device.CreateShaderResourceView(resource, Some(&desc), at) };
            };
        let uav_tex = |resource: &ID3D12Resource,
                       format: DXGI_FORMAT,
                       at: D3D12_CPU_DESCRIPTOR_HANDLE| {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV {
                        MipSlice: 0,
                        PlaneSlice: 0,
                    },
                },
            };
            // SAFETY: a live resource and a slot of our heap.
            unsafe {
                device.CreateUnorderedAccessView(resource, None::<&ID3D12Resource>, Some(&desc), at)
            };
        };
        let mut tables = Vec::with_capacity(count);
        for (k, output) in f.outputs.iter().take(count).enumerate() {
            let slot = (first.wrapping_add(k as u32) % TABLES) * TABLE;
            let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: shared.cpu + ((slot + at) * shared.step) as usize,
            };
            srv(&frame_a, picture_format, cpu(0));
            srv(&frame_b, picture_format, cpu(1));
            srv(f.depth, depth_format, cpu(2));
            srv(f.vectors, vectors_format, cpu(3));
            srv(&depth_a, depth_format, cpu(4));
            srv(&vectors_a, vectors_format, cpu(5));
            srv(f.picture, picture_format, cpu(6));
            uav_tex(&self.dilated, DXGI_FORMAT_R16G16B16A16_FLOAT, cpu(SRVS));
            let keys = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: self.vectors_size[0] * self.vectors_size[1],
                        ..Default::default()
                    },
                },
            };
            // SAFETY: a live buffer and a slot of our heap.
            unsafe {
                device.CreateUnorderedAccessView(
                    &self.keys,
                    None::<&ID3D12Resource>,
                    Some(&keys),
                    cpu(SRVS + 1),
                )
            };
            for (l, level) in self.levels.iter().enumerate() {
                uav_tex(
                    level,
                    DXGI_FORMAT_R16G16B16A16_FLOAT,
                    cpu(SRVS + 2 + l as u32),
                );
            }
            uav_tex(output, picture_format, cpu(TABLE - 1));
            tables.push(D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: shared.gpu + u64::from(slot * shared.step),
            });
        }

        let groups = |s: [u32; 2]| (s[0].div_ceil(8), s[1].div_ceil(8));
        let all_uav = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                    pResource: std::mem::ManuallyDrop::new(None),
                }),
            },
        };
        let level_size = &self.level_size;
        // SAFETY: an open list; our heap, root signature and pipelines, live
        // for the run; tables written above; resources that live at least as
        // long as the list (the context's, kept by the caller until its
        // lists have run; the caller's inputs and pictures, likewise).
        unsafe {
            let dispatch = |pass: usize,
                            table: D3D12_GPU_DESCRIPTOR_HANDLE,
                            c: &Constants,
                            size: [u32; 2]| {
                list.SetPipelineState(&shared.pipelines[pass]);
                list.SetComputeRoot32BitConstants(0, CONSTANTS, (c as *const Constants).cast(), 0);
                list.SetComputeRootDescriptorTable(1, table);
                let (x, y) = groups(size);
                list.Dispatch(x, y, 1);
                list.ResourceBarrier(std::slice::from_ref(&all_uav));
            };
            list.SetDescriptorHeaps(&[Some(shared.views.clone())]);
            list.SetComputeRootSignature(&shared.root);
            if !show_b {
                dispatch(PREP, tables[0], &base, vectors_size);
            }
            for (&table, t) in tables.iter().zip(times(count)) {
                let mut c = base;
                c.t = t;
                if !show_b {
                    // (all of level 0: the pyramid reads all of it)
                    dispatch(CLEAR, table, &c, level_size[0]);
                    dispatch(KEYS, table, &c, vectors_size);
                    dispatch(SCATTER, table, &c, vectors_size);
                    for l in 0..LEVELS {
                        c.level = l as u32;
                        dispatch(DOWN, table, &c, level_size[l + 1]);
                    }
                    for l in (0..LEVELS).rev() {
                        c.level = l as u32;
                        dispatch(UP, table, &c, level_size[l]);
                    }
                    c.level = 0;
                }
                dispatch(RESOLVE, table, &c, f.size);
            }
            // This frame becomes the frame before.
            let copy = |from: &ID3D12Resource, to: &ID3D12Resource| {
                list.ResourceBarrier(&[
                    transition(
                        from,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    ),
                    transition(to, HISTORY_REST, D3D12_RESOURCE_STATE_COPY_DEST),
                ]);
                list.CopyResource(to, from);
                list.ResourceBarrier(&[
                    transition(
                        from,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    ),
                    transition(to, D3D12_RESOURCE_STATE_COPY_DEST, HISTORY_REST),
                ]);
            };
            copy(f.picture, &history.picture);
            if let (Some(bare), Some(ours)) = (bare, &history.bare) {
                copy(bare, ours);
            }
            copy(f.depth, &depth_a);
            copy(f.vectors, &vectors_a);
        }
        history.vectors_size = vectors_size;
        history.depth_size = depth_size;
        history.vectors_scale = f.vectors_scale;
        history.valid = true;
        history.bare_valid = bare.is_some();
        Ok(replaced)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_at_even_steps() {
        assert_eq!(times(1).collect::<Vec<_>>(), [0.5]);
        assert_eq!(times(3).collect::<Vec<_>>(), [0.25, 0.5, 0.75]);
        assert_eq!(times(0).count(), 0);
    }

    #[test]
    fn rules_are_named() {
        assert_eq!(rules_off(""), 0);
        assert_eq!(rules_off("nogap, mvflip"), 8 | 256);
        assert_eq!(rules_off("nofringe,unknown"), 0x8000_0000);
    }

    #[test]
    fn pyramid_halves_rounding_up() {
        let sizes = level_sizes([1920, 1080]);
        assert_eq!(sizes.len(), LEVELS + 1);
        assert_eq!(sizes[0], [1920, 1080]);
        assert_eq!(sizes[1], [960, 540]);
        assert_eq!(sizes[4], [120, 68]);
        assert_eq!(sizes[6], [30, 17]);
        assert_eq!(level_sizes([1, 1]), vec![[1, 1]; LEVELS + 1]);
    }

    #[test]
    fn depth_formats_are_read_typeless_only() {
        assert_eq!(
            read_format(DXGI_FORMAT_R32_TYPELESS),
            Some(DXGI_FORMAT_R32_FLOAT)
        );
        assert_eq!(read_format(DXGI_FORMAT_D32_FLOAT), None);
        assert_eq!(
            read_format(DXGI_FORMAT_R16G16_FLOAT),
            Some(DXGI_FORMAT_R16G16_FLOAT)
        );
        assert_eq!(
            read_format(DXGI_FORMAT_R10G10B10A2_UNORM),
            Some(DXGI_FORMAT_R10G10B10A2_UNORM)
        );
    }

    /// Every pass compiles with the system's compiler (no card needed).
    #[test]
    fn passes_compile() {
        for pass in 0..PASSES {
            match compile_pass(pass) {
                Ok(code) => assert!(code.starts_with(b"DXBC"), "pass {pass}: no shader blob"),
                Err(e) => panic!("pass {pass} did not compile: {e}"),
            }
        }
    }

    /// CPU mirrors of the shader's maths, on tiny images: what the passes
    /// mean, not what the card does.
    mod mirror {
        /// `depth_texel` in the shader.
        fn depth_texel(q: [i32; 2], r: [u32; 2], d: [u32; 2]) -> [i32; 2] {
            [0, 1].map(|i| {
                let c = q[i].clamp(0, r[i] as i32 - 1);
                (((c as f32 + 0.5) * (d[i] as f32 / r[i] as f32)) as i32).min(d[i] as i32 - 1)
            })
        }

        #[test]
        fn depth_texel_maps_grids() {
            for x in 0..7 {
                assert_eq!(depth_texel([x, 2], [7, 5], [7, 5]), [x, 2]);
            }
            // vectors at twice the depth's size: two vector texels a depth texel
            assert_eq!(depth_texel([0, 0], [8, 8], [4, 4]), [0, 0]);
            assert_eq!(depth_texel([1, 1], [8, 8], [4, 4]), [0, 0]);
            assert_eq!(depth_texel([2, 3], [8, 8], [4, 4]), [1, 1]);
            assert_eq!(depth_texel([7, 9], [8, 8], [4, 4]), [3, 3]);
            assert_eq!(depth_texel([-3, 0], [8, 8], [4, 4]), [0, 0]);
        }

        /// The scatter key: nearer wins; within a depth step, slower wins.
        fn key(rz: f32, speed: f32) -> u32 {
            if rz <= 0.0 {
                return 1;
            }
            let q = ((rz.log2() + 40.0) * 3.8018).floor().max(0.0) as u32;
            ((q << 8) | (255 - (speed as i32).min(255) as u32)) + 1
        }

        #[test]
        fn nearer_then_slower_wins() {
            assert!(key(0.5, 30.0) > key(0.1, 0.0));
            assert!(key(0.5, 2.0) > key(0.51, 20.0));
            assert!(key(0.001, 0.0) > key(0.0, 0.0));
        }

        /// One row: B's texels carried to time `t` by motion `m` (pointing
        /// from B to A, A(p + m) = B(p)), the nearest winning a place;
        /// then each place resolved from A and B along the motion it got
        /// (nearest texel, no rules): the plain reprojection the passes
        /// refine.
        fn generate(a: &[f32], b: &[f32], m: &[f32], rz: &[f32], t: f32) -> Vec<f32> {
            let n = b.len();
            let mut keys = vec![0u32; n];
            let mut motion = vec![None; n];
            for o in 0..n {
                let k = key(rz[o], m[o].abs());
                let at = (o as f32 + (1.0 - t) * m[o]).floor() as i32;
                for q in [at, at + 1] {
                    if (0..n as i32).contains(&q) && k > keys[q as usize] {
                        keys[q as usize] = k;
                        motion[q as usize] = Some(m[o]);
                    }
                }
            }
            (0..n)
                .map(|p| {
                    let v = motion[p].unwrap_or(m[p]);
                    let c = p as f32 + 0.5;
                    let sample =
                        |s: &[f32], x: f32| s[(x.floor() as i32).clamp(0, n as i32 - 1) as usize];
                    sample(a, c + t * v) * (1.0 - t) + sample(b, c - (1.0 - t) * v) * t
                })
                .collect()
        }

        #[test]
        fn a_moving_dot_lands_half_way() {
            // A dot at 4 in A and at 8 in B: it moved +4, so B's vectors
            // point -4 (to where it was in A).
            let mut a = vec![0.0; 16];
            let mut b = vec![0.0; 16];
            a[4] = 1.0;
            b[8] = 1.0;
            let m = vec![-4.0; 16];
            let rz = vec![0.5; 16];
            let mid = generate(&a, &b, &m, &rz, 0.5);
            let brightest = (0..16).max_by(|&i, &j| mid[i].total_cmp(&mid[j])).unwrap();
            assert_eq!(brightest, 6);
            assert!((mid[6] - 1.0).abs() < 1e-6, "{mid:?}");
            assert!(
                mid.iter().enumerate().all(|(i, v)| i == 6 || *v == 0.0),
                "{mid:?}"
            );
            // at a quarter of the way, a quarter of the way
            let early = generate(&a, &b, &m, &rz, 0.25);
            assert_eq!(early.iter().position(|v| *v == 1.0), Some(5));
        }

        #[test]
        fn still_frames_stay() {
            let a: Vec<f32> = (0..12).map(|i| i as f32).collect();
            let m = vec![0.0; 12];
            let rz = vec![0.3; 12];
            assert_eq!(generate(&a, &a, &m, &rz, 0.5), a);
        }
    }
}
