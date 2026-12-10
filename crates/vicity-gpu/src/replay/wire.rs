//! What a capture holds and how it is written: plain little-endian bytes,
//! fields in order, read on the machine that wrote it. A capture is a folder
//! of files ([`FRAME`] and the ones it points into); [`Frame::open`] reads
//! one and checks that everything it points at is there.
//!
//! Reading never trusts a length: a count is refused before anything is
//! made for it if the bytes left cannot hold it, and a truncated or corrupt
//! file is an error, not a panic.

use std::path::Path;

use super::gpu;

/// Version of the frame layout. A capture of another version is refused:
/// existing command tags keep their layouts within a version only.
pub const VERSION: u32 = 1;
/// The first bytes of [`FRAME`].
pub const MAGIC: [u8; 8] = *b"JXCAPFRM";

/// The files of a capture. All end in `.jxcap` (or `.jxcap.png`): they hold
/// the game's data and are kept out of the repository and the log bundle by
/// that extension.
pub const FRAME: &str = "frame.jxcap";
/// Contents of the card's memory at the frame's start ([`Content`]).
pub const CONTENTS: &str = "contents.jxcap";
/// What the CPU wrote between submissions ([`Delta`]).
pub const DELTAS: &str = "deltas.jxcap";
/// Shader code ([`Code`]).
pub const SHADERS: &str = "shaders.jxcap";
/// Presented pictures ([`Present`]).
pub const PRESENT: &str = "present.jxcap";

/// Why bytes could not be read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bad(pub String);

impl Bad {
    fn new(what: &str) -> Bad {
        Bad(what.to_owned())
    }
}

impl std::fmt::Display for Bad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the capture cannot be read: {}", self.0)
    }
}

impl std::error::Error for Bad {}

/// Bytes being read.
pub struct Dec<'a> {
    pub bytes: &'a [u8],
}

impl<'a> Dec<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Dec { bytes }
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Bad> {
        if self.bytes.len() < n {
            return Err(Bad::new("it ends too early"));
        }
        let (head, tail) = self.bytes.split_at(n);
        self.bytes = tail;
        Ok(head)
    }

    /// A count of things of at least one byte each, refused if the bytes
    /// left cannot hold that many.
    fn count(&mut self) -> Result<usize, Bad> {
        let n = u32::get(self)? as usize;
        if n > self.bytes.len() {
            return Err(Bad::new("a list longer than the file"));
        }
        Ok(n)
    }
}

/// A value that can be written and read back.
pub trait Wire: Sized {
    fn put(&self, out: &mut Vec<u8>);
    fn get(from: &mut Dec) -> Result<Self, Bad>;
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn put(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn get(from: &mut Dec) -> Result<Self, Bad> {
                let bytes = from.take(size_of::<$t>())?;
                Ok(<$t>::from_le_bytes(bytes.try_into().map_err(|_| Bad::new("a number"))?))
            }
        }
    )*};
}
numbers!(u8, u16, u32, i32, u64, f32);

impl Wire for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn get(from: &mut Dec) -> Result<Self, Bad> {
        match u8::get(from)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Bad::new("a yes or no that is neither")),
        }
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        (self.len() as u32).put(out);
        for x in self {
            x.put(out);
        }
    }
    fn get(from: &mut Dec) -> Result<Self, Bad> {
        // Every value takes a byte at least: a wild count is refused, and
        // room grows with what was read, not with what the count says.
        let n = from.count()?;
        let mut all = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            all.push(T::get(from)?);
        }
        Ok(all)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.is_some().put(out);
        if let Some(x) = self {
            x.put(out);
        }
    }
    fn get(from: &mut Dec) -> Result<Self, Bad> {
        Ok(if bool::get(from)? {
            Some(T::get(from)?)
        } else {
            None
        })
    }
}

impl<T: Wire + Copy + Default, const N: usize> Wire for [T; N] {
    fn put(&self, out: &mut Vec<u8>) {
        for x in self {
            x.put(out);
        }
    }
    fn get(from: &mut Dec) -> Result<Self, Bad> {
        let mut all = [T::default(); N];
        for x in &mut all {
            *x = T::get(from)?;
        }
        Ok(all)
    }
}

impl Wire for String {
    fn put(&self, out: &mut Vec<u8>) {
        (self.len() as u32).put(out);
        out.extend_from_slice(self.as_bytes());
    }
    fn get(from: &mut Dec) -> Result<Self, Bad> {
        let n = u32::get(from)? as usize;
        String::from_utf8(from.take(n)?.to_vec()).map_err(|_| Bad::new("a name that is not text"))
    }
}

/// Bytes copied whole.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Blob(pub Vec<u8>);

impl Wire for Blob {
    fn put(&self, out: &mut Vec<u8>) {
        (self.0.len() as u64).put(out);
        out.extend_from_slice(&self.0);
    }
    fn get(from: &mut Dec) -> Result<Self, Bad> {
        let n = u64::get(from)?;
        let n = usize::try_from(n).map_err(|_| Bad::new("it ends too early"))?;
        Ok(Blob(from.take(n)?.to_vec()))
    }
}

macro_rules! tuples {
    ($($t:ident $i:tt),*) => {
        impl<$($t: Wire),*> Wire for ($($t,)*) {
            fn put(&self, out: &mut Vec<u8>) {
                $(self.$i.put(out);)*
            }
            fn get(from: &mut Dec) -> Result<Self, Bad> {
                Ok(($($t::get(from)?,)*))
            }
        }
    };
}
tuples!(A 0, B 1);
tuples!(A 0, B 1, C 2);

macro_rules! wire_struct {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $f:ident : $t:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name { $($(#[$fmeta])* pub $f: $t),* }
        impl Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                $(self.$f.put(out);)*
            }
            fn get(from: &mut Dec) -> Result<Self, Bad> {
                Ok($name { $($f: <$t>::get(from)?),* })
            }
        }
    };
}

macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $tag:literal $var:ident { $($f:ident : $t:ty),* $(,)? }),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        pub enum $name { $($(#[$vmeta])* $var { $($f: $t),* }),* }
        impl Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                match self {
                    $($name::$var { $($f),* } => {
                        out.push($tag);
                        $($f.put(out);)*
                    })*
                }
            }
            fn get(from: &mut Dec) -> Result<Self, Bad> {
                Ok(match u8::get(from)? {
                    $($tag => $name::$var { $($f: <$t>::get(from)?),* },)*
                    _ => return Err(Bad::new("a kind that does not exist")),
                })
            }
        }
    };
}

/// No object.
pub const NONE: u32 = 0;
/// All subresources.
pub const ALL: u32 = u32::MAX;

/// What a descriptor slot holds: the view last made in it. `res` and
/// `counter` are object ids; `desc` the view's description as D3D12 lays it
/// out (a sampler's is the longest: 52 bytes). In a capture file a constant
/// buffer view's buffer is in `res` and, in place of the address, the
/// offset in it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Slot {
    pub kind: u8,
    /// Whether a description was given.
    pub described: u8,
    pub pad: u16,
    pub res: u32,
    pub counter: u32,
    pub desc: [u8; 52],
}

/// Kinds of [`Slot`].
pub mod slot {
    pub const EMPTY: u8 = 0;
    pub const CBV: u8 = 1;
    pub const SRV: u8 = 2;
    pub const UAV: u8 = 3;
    pub const SAMPLER: u8 = 4;
    pub const RTV: u8 = 5;
    pub const DSV: u8 = 6;
}

impl Slot {
    pub const EMPTY: Slot = Slot {
        kind: slot::EMPTY,
        described: 0,
        pad: 0,
        res: NONE,
        counter: NONE,
        desc: [0; 52],
    };

    /// Whether the view goes in a heap of samplers (`sampler`) or of
    /// buffer and texture views: one of the other kind is of another size.
    pub fn fits(&self, sampler: bool) -> bool {
        if sampler {
            matches!(self.kind, slot::EMPTY | slot::SAMPLER)
        } else {
            matches!(self.kind, slot::EMPTY | slot::CBV | slot::SRV | slot::UAV)
        }
    }

    /// A slot of `kind` with the description at `desc` (`size` bytes), if any.
    ///
    /// # Safety
    /// `desc` is null or points at a description of `size` bytes.
    pub unsafe fn new(kind: u8, res: u32, counter: u32, desc: *const u8, size: usize) -> Slot {
        let mut s = Slot {
            kind,
            res,
            counter,
            ..Slot::EMPTY
        };
        if !desc.is_null() {
            s.described = 1;
            // SAFETY: the caller's description, at most 52 bytes of it.
            unsafe { std::ptr::copy_nonoverlapping(desc, s.desc.as_mut_ptr(), size.min(52)) };
        }
        s
    }

    /// A constant buffer view's address (or its offset, in a file).
    pub fn address(&self) -> u64 {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(&self.desc[..8]);
        u64::from_le_bytes(bytes)
    }

    pub fn set_address(&mut self, address: u64) {
        self.desc[..8].copy_from_slice(&address.to_le_bytes());
    }
}

impl Wire for Slot {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(self.kind);
        out.push(self.described);
        self.res.put(out);
        self.counter.put(out);
        // Most descriptions are 40 bytes or less.
        let n = self.desc.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        out.push(n as u8);
        out.extend_from_slice(&self.desc[..n]);
    }
    fn get(from: &mut Dec) -> Result<Self, Bad> {
        let (kind, described) = (u8::get(from)?, u8::get(from)?);
        if kind > slot::DSV || described > 1 {
            return Err(Bad::new("a view of a kind that does not exist"));
        }
        let (res, counter) = (u32::get(from)?, u32::get(from)?);
        let n = u8::get(from)? as usize;
        if n > 52 {
            return Err(Bad::new("a view's description"));
        }
        let mut desc = [0; 52];
        desc[..n].copy_from_slice(from.take(n)?);
        Ok(Slot {
            kind,
            described,
            pad: 0,
            res,
            counter,
            desc,
        })
    }
}

wire_enum! {
    /// A GPU address.
    Va {
        0 Null {},
        1 At { res: u32, offset: u64 },
        /// In no buffer the recorder knows.
        2 Unknown { address: u64 },
    }
}

wire_enum! {
    /// One side of a texture copy.
    Loc {
        0 Sub { res: u32, sub: u32 },
        1 Placed { res: u32, offset: u64, format: i32, size: [u32; 3], pitch: u32 },
    }
}

wire_enum! {
    /// One barrier of a `ResourceBarrier` call.
    Barrier {
        0 Transition { flags: i32, res: u32, sub: u32, before: i32, after: i32 },
        1 Alias { flags: i32, before: u32, after: u32 },
        2 Uav { flags: i32, res: u32 },
    }
}

wire_enum! {
    /// One barrier of an enhanced `Barrier` call, in its group's order:
    /// `sync`, `access` and `layout` are before and after.
    Group {
        0 Global { sync: [i32; 2], access: [i32; 2] },
        /// `range` is `D3D12_BARRIER_SUBRESOURCE_RANGE`'s six numbers.
        1 Texture { sync: [i32; 2], access: [i32; 2], layout: [i32; 2], res: u32, range: [u32; 6], flags: i32 },
        2 Buffer { sync: [i32; 2], access: [i32; 2], res: u32, offset: u64, size: u64 },
    }
}

wire_enum! {
    /// A command of a list, objects by id, views by what they hold.
    Cmd {
        1 Draw { vertices: u32, instances: u32, first: u32, first_instance: u32 },
        2 DrawIndexed { indices: u32, instances: u32, first: u32, base: i32, first_instance: u32 },
        3 Dispatch { groups: [u32; 3] },
        4 DispatchMesh { groups: [u32; 3] },
        5 CopyBuffer { dst: u32, dst_at: u64, src: u32, src_at: u64, len: u64 },
        6 CopyTexture { dst: Loc, at: [u32; 3], src: Loc, part: Option<[u32; 6]> },
        7 CopyResource { dst: u32, src: u32 },
        8 Resolve { dst: u32, dst_sub: u32, src: u32, src_sub: u32, format: i32 },
        9 ResolveRegion { dst: u32, dst_sub: u32, at: [u32; 2], src: u32, src_sub: u32, part: Option<[i32; 4]>, format: i32, mode: i32 },
        10 Topology { kind: i32 },
        11 Viewports { all: Vec<[f32; 6]> },
        12 Scissors { all: Vec<[i32; 4]> },
        13 BlendFactor { factor: Option<[f32; 4]> },
        14 StencilRef { value: u32 },
        15 Pipeline { pso: u32 },
        16 Barriers { all: Vec<Barrier> },
        17 Heaps { heaps: Vec<u32> },
        18 RootSignature { graphics: bool, root: u32 },
        19 Table { graphics: bool, param: u32, heap: u32, slot: u32 },
        20 Constants { graphics: bool, param: u32, offset: u32, values: Vec<u32> },
        21 RootView { graphics: bool, kind: u8, param: u32, va: Va },
        22 IndexBuffer { view: Option<(Va, u32, i32)> },
        23 VertexBuffers { start: u32, count: u32, views: Option<Vec<(Va, u32, u32)>> },
        24 Targets { colors: Vec<Slot>, depth: Option<Slot> },
        25 ClearDepth { view: Slot, flags: i32, depth: f32, stencil: u8, rects: Vec<[i32; 4]> },
        26 ClearTarget { view: Slot, color: [f32; 4], rects: Vec<[i32; 4]> },
        27 Discard { res: u32, rects: Vec<[i32; 4]>, subs: Option<[u32; 2]> },
        28 BeginQuery { heap: u32, kind: i32, index: u32 },
        29 EndQuery { heap: u32, kind: i32, index: u32 },
        30 ResolveQuery { heap: u32, kind: i32, first: u32, count: u32, dst: u32, at: u64 },
        31 Indirect { signature: u32, most: u32, args: u32, at: u64, count: u32, count_at: u64 },
        32 WriteImmediate { all: Vec<(Va, u32, i32)> },
        33 DepthBounds { min: f32, max: f32 },
        /// An enhanced `Barrier` call (the layer's own waits and the
        /// title's barriers), its groups' barriers in order.
        34 Enhanced { all: Vec<Group> },
        35 ClearUavFloat { heap: u32, index: u32, view: Slot, color: [f32; 4], rects: Vec<[i32; 4]> },
        36 Predication { res: u32, at: u64, op: i32 },
        37 DepthBias { bias: f32, clamp: f32, slope: f32 },
    }
}

/// The highest kind number of [`Cmd`].
#[cfg(test)]
const LAST_CMD: u8 = 37;

impl Cmd {
    /// The commands of a list's bytes.
    pub fn all(bytes: &[u8]) -> Result<Vec<Cmd>, Bad> {
        let mut from = Dec::new(bytes);
        let mut all = Vec::new();
        while !from.bytes.is_empty() {
            all.push(Cmd::get(&mut from)?);
        }
        Ok(all)
    }

    /// Whether it makes the card work (and is timed on its own).
    pub fn works(&self) -> bool {
        self.runs_shaders()
            || matches!(
                self,
                Cmd::CopyBuffer { .. }
                    | Cmd::CopyTexture { .. }
                    | Cmd::CopyResource { .. }
                    | Cmd::Resolve { .. }
                    | Cmd::ResolveRegion { .. }
                    | Cmd::ClearDepth { .. }
                    | Cmd::ClearTarget { .. }
                    | Cmd::ClearUavFloat { .. }
                    | Cmd::Discard { .. }
                    | Cmd::ResolveQuery { .. }
                    | Cmd::WriteImmediate { .. }
            )
    }

    pub fn is_barrier(&self) -> bool {
        matches!(self, Cmd::Barriers { .. } | Cmd::Enhanced { .. })
    }

    /// Whether it runs the pipeline bound.
    pub fn runs_shaders(&self) -> bool {
        matches!(
            self,
            Cmd::Draw { .. }
                | Cmd::DrawIndexed { .. }
                | Cmd::Dispatch { .. }
                | Cmd::DispatchMesh { .. }
                | Cmd::Indirect { .. }
        )
    }
}

wire_struct! {
    HeapProps { kind: i32, cpu: i32, pool: i32 }
}

wire_struct! {
    /// A resource description (`D3D12_RESOURCE_DESC`).
    Desc {
        dimension: i32,
        alignment: u64,
        width: u64,
        height: u32,
        depth: u16,
        mips: u16,
        format: i32,
        samples: [u32; 2],
        layout: i32,
        flags: i32,
    }
}

wire_struct! {
    Heap { id: u32, size: u64, props: HeapProps, alignment: u64, flags: i32 }
}

wire_enum! {
    /// How a resource got its memory.
    Place {
        0 Committed { props: HeapProps, flags: i32 },
        1 Placed { heap: u32, offset: u64 },
        /// A swap chain's buffer.
        2 BackBuffer {},
    }
}

wire_struct! {
    Resource {
        id: u32,
        place: Place,
        desc: Desc,
        /// Made with an initial layout (`CreateCommittedResource3`,
        /// `CreatePlacedResource2`): `made_in` and `state` are barrier
        /// layouts, not resource states.
        layouts: bool,
        /// The state (or layout) it was made in.
        made_in: i32,
        clear: Option<[u32; 5]>,
        /// Formats its views may take besides its own (made in a layout).
        castable: Vec<i32>,
        /// Its states at the start of the frame: one, or one for each
        /// subresource. Buffers start in the common state.
        state: Vec<u32>,
        /// Not the one in use where placed resources overlap: its contents
        /// are not in the capture.
        idle: bool,
        /// Made after the frame started.
        late: bool,
        name: String,
    }
}

wire_enum! {
    /// A part of a pipeline description.
    Part {
        0 Root { root: u32 },
        /// Shader code: the number of its blob ([`Frame::codes`]).
        1 Code { kind: i32, blob: u32 },
        /// Plain data.
        2 Plain { kind: i32, data: Blob },
        3 Layout { elements: Vec<(String, [u32; 6])> },
    }
}

wire_struct! {
    Pipeline { id: u32, parts: Vec<Part>, name: String }
}

wire_struct! {
    /// Bytes in [`SHADERS`].
    Code { at: u64, len: u64, hash: [u8; 32] }
}

wire_struct! {
    Signature { id: u32, stride: u32, args: Vec<[u32; 4]>, root: u32 }
}

wire_struct! {
    DescriptorHeap { id: u32, kind: i32, count: u32, flags: i32, runs: Vec<(u32, u32, Slot)> }
}

wire_struct! {
    QueryHeap { id: u32, kind: i32, count: u32 }
}

wire_struct! {
    List { kind: i32, commands: Blob }
}

wire_struct! {
    /// Bytes the CPU (or an earlier submission) put into a buffer the CPU
    /// sees, by the time a submission went to the card (in [`DELTAS`]).
    Delta { res: u32, at: u64, len: u64, file: u64 }
}

wire_struct! {
    Submit {
        frame: u32,
        /// Lists by number; [`MISSING`] for one that was not recorded.
        lists: Vec<u32>,
        deltas: Vec<Delta>,
        /// Descriptor slots written since the submission before.
        views: Vec<(u32, u32, Slot)>,
    }
}

/// In [`Submit::lists`].
pub const MISSING: u32 = u32::MAX;

wire_struct! {
    /// Contents at the start of the frame, in [`CONTENTS`]: of a buffer,
    /// `len` bytes from `first`; of a texture, `count` subresources from
    /// `first`, laid out as `GetCopyableFootprints` lays them out.
    Content {
        res: u32,
        first: u64,
        count: u32,
        len: u64,
        /// Where in the file; [`ZERO`] if all bytes are zero.
        file: u64,
    }
}

/// In [`Content::file`].
pub const ZERO: u64 = u64::MAX;

wire_struct! {
    /// A frame's picture: a texture as it was when presented (in
    /// [`PRESENT`]).
    Present { submits: u32, res: u32, width: u32, height: u32, format: i32, pitch: u32, file: u64 }
}

wire_struct! {
    Frame {
        adapter: String,
        vendor: u32,
        device: u32,
        /// What the recorder could not record, and how it went.
        notes: Vec<String>,
        heaps: Vec<Heap>,
        resources: Vec<Resource>,
        roots: Vec<(u32, Blob)>,
        codes: Vec<Code>,
        pipelines: Vec<Pipeline>,
        signatures: Vec<Signature>,
        descriptor_heaps: Vec<DescriptorHeap>,
        query_heaps: Vec<QueryHeap>,
        lists: Vec<List>,
        submits: Vec<Submit>,
        contents: Vec<Content>,
        presents: Vec<Present>,
    }
}

/// Sizes of the files a frame points into, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    pub contents: u64,
    pub deltas: u64,
    pub shaders: u64,
    pub present: u64,
}

/// The most subresources a D3D12 resource has (mips, array slices and
/// planes): what the contents of one piece may span.
pub const MOST_SUBRESOURCES: u32 = 1 << 16;

/// The most a part a frame points at may be: what one piece of a capture
/// is copied in (the recorder's read-back buffers are 256 MB).
pub const MOST: u64 = 1 << 30;

/// Whether `len` bytes at `at` lie in a file of `size` bytes.
fn inside(at: u64, len: u64, size: u64) -> bool {
    len <= MOST && at.checked_add(len).is_some_and(|end| end <= size)
}

impl Frame {
    /// The bytes of a frame file: magic, version, the frame.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        VERSION.put(&mut out);
        self.put(&mut out);
        out
    }

    /// A frame from a frame file's bytes; its version must be this one's.
    pub fn from_bytes(bytes: &[u8]) -> Result<Frame, Bad> {
        let mut from = Dec::new(bytes);
        if from.take(MAGIC.len()).ok() != Some(&MAGIC[..]) {
            return Err(Bad::new("it is not a frame capture"));
        }
        let version = u32::get(&mut from)?;
        if version != VERSION {
            let when = if version > VERSION {
                "a newer"
            } else {
                "an older"
            };
            return Err(Bad(format!(
                "it was made by {when} version of the recorder (layout {version}; this build reads {VERSION})"
            )));
        }
        let frame = Frame::get(&mut from)?;
        if !from.bytes.is_empty() {
            return Err(Bad::new("bytes after its end"));
        }
        Ok(frame)
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_bytes())
    }

    /// The frame of a capture's folder, checked against the files it points
    /// into ([`Frame::check`]).
    pub fn open(folder: &Path) -> anyhow::Result<Frame> {
        let bytes = std::fs::read(folder.join(FRAME))?;
        let frame = Frame::from_bytes(&bytes)?;
        let size = |name: &str| std::fs::metadata(folder.join(name)).map_or(0, |m| m.len());
        let sizes = Sizes {
            contents: size(CONTENTS),
            deltas: size(DELTAS),
            shaders: size(SHADERS),
            present: size(PRESENT),
        };
        frame.check(&sizes)?;
        Ok(frame)
    }

    /// That everything the frame points at is there: the parts of the other
    /// files (`sizes`), and the lists, shader code and resources it names by
    /// number. What reads a capture may then index by them.
    pub fn check(&self, sizes: &Sizes) -> Result<(), Bad> {
        let bad = |what: String| Err(Bad(what));
        for (i, c) in self.codes.iter().enumerate() {
            if !inside(c.at, c.len, sizes.shaders) {
                return bad(format!("shader {i} lies outside {SHADERS}"));
            }
        }
        for p in &self.pipelines {
            for part in &p.parts {
                if let Part::Code { blob, .. } = part
                    && *blob as usize >= self.codes.len()
                {
                    return bad(format!(
                        "pipeline {} names shader {blob}, which is not there",
                        p.id
                    ));
                }
            }
        }
        for (i, c) in self.contents.iter().enumerate() {
            if c.len > MOST || c.file != ZERO && !inside(c.file, c.len, sizes.contents) {
                return bad(format!("contents {i} lie outside {CONTENTS}"));
            }
            if c.count > MOST_SUBRESOURCES {
                return bad(format!("contents {i} are of {} subresources", c.count));
            }
        }
        for h in &self.descriptor_heaps {
            // Only heaps shaders see are kept: of views (0) or samplers (1).
            if !matches!(h.kind, 0 | 1) || h.count == 0 {
                return bad(format!(
                    "descriptor heap {} is of kind {} and {} views",
                    h.id, h.kind, h.count
                ));
            }
            if h.runs.iter().any(|&(first, n, s)| {
                n == 0
                    || u64::from(first) + u64::from(n) > u64::from(h.count)
                    || !s.fits(h.kind == 1)
            }) {
                return bad(format!("views of descriptor heap {} lie outside it", h.id));
            }
        }
        for (i, s) in self.submits.iter().enumerate() {
            if let Some(l) = s
                .lists
                .iter()
                .find(|&&l| l != MISSING && l as usize >= self.lists.len())
            {
                return bad(format!("submission {i} names list {l}, which is not there"));
            }
            if s.deltas
                .iter()
                .any(|d| !inside(d.file, d.len, sizes.deltas))
            {
                return bad(format!("a change of submission {i} lies outside {DELTAS}"));
            }
        }
        for (i, p) in self.presents.iter().enumerate() {
            // A row holds the width's texels, of four bytes at least.
            let len = u64::from(p.pitch).checked_mul(u64::from(p.height));
            if !len.is_some_and(|len| inside(p.file, len, sizes.present))
                || u64::from(p.width) * 4 > u64::from(p.pitch)
            {
                return bad(format!("picture {i} lies outside {PRESENT}"));
            }
        }
        for r in &self.resources {
            // As `gpu::subresources` counts them, without overflowing.
            let [mips, arrays, planes] = gpu::shape(&r.desc).map(u64::from);
            let subs = if r.desc.dimension == 1 {
                1
            } else {
                mips * arrays * planes
            };
            if subs > u64::from(MOST_SUBRESOURCES) {
                return bad(format!("resource {} is of {subs} subresources", r.id));
            }
            if r.state.is_empty() || r.state.len() as u64 > subs {
                return bad(format!("resource {} has {} states", r.id, r.state.len()));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn there_and_back<T: Wire + PartialEq + std::fmt::Debug>(x: &T) {
        let mut out = Vec::new();
        x.put(&mut out);
        let mut from = Dec::new(&out);
        assert_eq!(&T::get(&mut from).unwrap(), x);
        assert!(from.bytes.is_empty(), "bytes left over");
        // Cut anywhere, it is refused and does not panic.
        for n in 0..out.len() {
            assert!(T::get(&mut Dec::new(&out[..n])).is_err());
        }
    }

    fn view() -> Slot {
        let mut desc = [0; 52];
        desc[3] = 7;
        desc[51] = 9;
        Slot {
            kind: slot::SAMPLER,
            described: 1,
            pad: 0,
            res: 4,
            counter: 5,
            desc,
        }
    }

    fn at() -> Va {
        Va::At {
            res: 3,
            offset: 1 << 40,
        }
    }

    pub(crate) fn every_command() -> Vec<Cmd> {
        let placed = Loc::Placed {
            res: 5,
            offset: 512,
            format: 28,
            size: [4, 5, 6],
            pitch: 256,
        };
        let rects = vec![[1, 2, 3, 4]];
        vec![
            Cmd::Draw {
                vertices: 1,
                instances: 2,
                first: 3,
                first_instance: 4,
            },
            Cmd::DrawIndexed {
                indices: 1,
                instances: 2,
                first: 3,
                base: -4,
                first_instance: 5,
            },
            Cmd::Dispatch { groups: [1, 2, 3] },
            Cmd::DispatchMesh { groups: [4, 5, 6] },
            Cmd::CopyBuffer {
                dst: 1,
                dst_at: 2,
                src: 3,
                src_at: 4,
                len: 5,
            },
            Cmd::CopyTexture {
                dst: Loc::Sub { res: 1, sub: 2 },
                at: [3, 4, 5],
                src: placed,
                part: Some([1, 2, 3, 4, 5, 6]),
            },
            Cmd::CopyResource { dst: 1, src: 2 },
            Cmd::Resolve {
                dst: 1,
                dst_sub: 2,
                src: 3,
                src_sub: 4,
                format: 28,
            },
            Cmd::ResolveRegion {
                dst: 1,
                dst_sub: 2,
                at: [3, 4],
                src: 5,
                src_sub: 6,
                part: Some([0, 1, 2, 3]),
                format: 28,
                mode: 1,
            },
            Cmd::Topology { kind: 4 },
            Cmd::Viewports {
                all: vec![[0.0, 1.0, 2.0, 3.0, 0.5, 1.0]; 2],
            },
            Cmd::Scissors { all: rects.clone() },
            Cmd::BlendFactor {
                factor: Some([0.1, 0.2, 0.3, 0.4]),
            },
            Cmd::BlendFactor { factor: None },
            Cmd::StencilRef { value: 255 },
            Cmd::Pipeline { pso: 9 },
            Cmd::Barriers {
                all: vec![
                    Barrier::Transition {
                        flags: 1,
                        res: 2,
                        sub: ALL,
                        before: 4,
                        after: 8,
                    },
                    Barrier::Alias {
                        flags: 0,
                        before: 1,
                        after: 2,
                    },
                    Barrier::Uav { flags: 0, res: 0 },
                ],
            },
            Cmd::Heaps { heaps: vec![1, 2] },
            Cmd::RootSignature {
                graphics: true,
                root: 3,
            },
            Cmd::Table {
                graphics: false,
                param: 1,
                heap: 2,
                slot: 1 << 20,
            },
            Cmd::Constants {
                graphics: true,
                param: 1,
                offset: 2,
                values: vec![3, 4, 5],
            },
            Cmd::RootView {
                graphics: true,
                kind: slot::CBV,
                param: 1,
                va: at(),
            },
            Cmd::IndexBuffer {
                view: Some((at(), 5, 42)),
            },
            Cmd::IndexBuffer { view: None },
            Cmd::VertexBuffers {
                start: 1,
                count: 1,
                views: Some(vec![(Va::Unknown { address: 5 }, 6, 7)]),
            },
            Cmd::VertexBuffers {
                start: 1,
                count: 3,
                views: None,
            },
            Cmd::Targets {
                colors: vec![view(); 3],
                depth: Some(view()),
            },
            Cmd::ClearDepth {
                view: view(),
                flags: 3,
                depth: 0.5,
                stencil: 7,
                rects: rects.clone(),
            },
            Cmd::ClearTarget {
                view: view(),
                color: [1.0, 2.0, 3.0, 4.0],
                rects: Vec::new(),
            },
            Cmd::Discard {
                res: 1,
                rects: rects.clone(),
                subs: Some([0, 2]),
            },
            Cmd::BeginQuery {
                heap: 1,
                kind: 0,
                index: 2,
            },
            Cmd::EndQuery {
                heap: 1,
                kind: 2,
                index: 3,
            },
            Cmd::ResolveQuery {
                heap: 1,
                kind: 2,
                first: 3,
                count: 4,
                dst: 5,
                at: 6,
            },
            Cmd::Indirect {
                signature: 1,
                most: 2,
                args: 3,
                at: 4,
                count: 5,
                count_at: 6,
            },
            Cmd::WriteImmediate {
                all: vec![(at(), 1, 2), (Va::Null {}, 3, 4)],
            },
            Cmd::DepthBounds {
                min: 0.25,
                max: 0.75,
            },
            Cmd::Enhanced {
                all: vec![
                    Group::Global {
                        sync: [1, 2],
                        access: [0, i32::MIN],
                    },
                    Group::Texture {
                        sync: [4, 8],
                        access: [16, 32],
                        layout: [-1, 3],
                        res: 7,
                        range: [0, 1, 0, 1, 0, 1],
                        flags: 1,
                    },
                    Group::Buffer {
                        sync: [1, 1],
                        access: [8, 8],
                        res: 6,
                        offset: 0,
                        size: u64::MAX,
                    },
                ],
            },
            Cmd::ClearUavFloat {
                heap: 10,
                index: 7,
                view: view(),
                color: [0.0, 1.0, 0.5, -0.25],
                rects,
            },
            Cmd::Predication {
                res: 42,
                at: 16,
                op: 1,
            },
            Cmd::DepthBias {
                bias: 1.5,
                clamp: 0.0,
                slope: -2.0,
            },
        ]
    }

    #[test]
    fn every_command_comes_back() {
        let all = every_command();
        let mut bytes = Vec::new();
        for c in &all {
            there_and_back(c);
            c.put(&mut bytes);
        }
        assert_eq!(Cmd::all(&bytes).unwrap(), all);
        assert!(Cmd::all(&[250]).is_err());
        assert!(Cmd::all(&[0]).is_err(), "no command has kind 0");
        // Every kind there is stands in the list above.
        let kinds: std::collections::BTreeSet<u8> = all
            .iter()
            .map(|c| {
                let mut out = Vec::new();
                c.put(&mut out);
                out[0]
            })
            .collect();
        assert_eq!(
            kinds.into_iter().collect::<Vec<_>>(),
            (1..=LAST_CMD).collect::<Vec<u8>>()
        );
        assert!(
            Cmd::all(&[LAST_CMD + 1]).is_err(),
            "a kind was added: bring LAST_CMD and the list above up to date"
        );
    }

    #[test]
    fn wild_counts_are_refused_before_room_is_made() {
        // A list of four thousand million commands in nine bytes.
        let mut bytes = vec![34];
        u32::MAX.put(&mut bytes);
        bytes.extend([0; 4]);
        assert_eq!(
            Cmd::all(&bytes).unwrap_err(),
            Bad::new("a list longer than the file")
        );
        // A blob of 2^63 bytes, a name of 4 GB.
        let mut blob = Vec::new();
        (1u64 << 63).put(&mut blob);
        assert!(Blob::get(&mut Dec::new(&blob)).is_err());
        let mut name = Vec::new();
        u32::MAX.put(&mut name);
        assert!(String::get(&mut Dec::new(&name)).is_err());
        // A view description longer than any; a yes that is neither.
        let mut s = Vec::new();
        Slot::EMPTY.put(&mut s);
        s[10] = 53;
        assert!(Slot::get(&mut Dec::new(&s)).is_err());
        assert!(bool::get(&mut Dec::new(&[2])).is_err());
    }

    pub(crate) fn a_frame() -> Frame {
        let props = HeapProps {
            kind: 4,
            cpu: 3,
            pool: 1,
        };
        let desc = Desc {
            dimension: 3,
            alignment: 65536,
            width: 1 << 33,
            height: 5,
            depth: 6,
            mips: 7,
            format: 28,
            samples: [1, 0],
            layout: 1,
            flags: 4,
        };
        let resource = Resource {
            id: 2,
            place: Place::Placed {
                heap: 1,
                offset: 65536,
            },
            desc,
            layouts: true,
            made_in: -1,
            clear: Some([28, 1, 2, 3, 4]),
            castable: vec![87, 91],
            state: vec![1, 2, 3],
            idle: false,
            late: true,
            name: "a texture".into(),
        };
        let mut commands = Vec::new();
        for c in every_command() {
            c.put(&mut commands);
        }
        Frame {
            adapter: "a card".into(),
            vendor: 0x1002,
            device: 0x744c,
            notes: vec!["nothing".into()],
            heaps: vec![Heap {
                id: 1,
                size: 64 << 20,
                props: props.clone(),
                alignment: 65536,
                flags: 0x84,
            }],
            resources: vec![
                resource.clone(),
                Resource {
                    place: Place::Committed { props, flags: 8 },
                    layouts: false,
                    made_in: 0,
                    ..resource.clone()
                },
                Resource {
                    place: Place::BackBuffer {},
                    clear: None,
                    castable: Vec::new(),
                    ..resource
                },
            ],
            roots: vec![(3, Blob(vec![1, 2, 3]))],
            codes: vec![Code {
                at: 1,
                len: 2,
                hash: [7; 32],
            }],
            pipelines: vec![Pipeline {
                id: 4,
                parts: vec![
                    Part::Root { root: 3 },
                    Part::Code { kind: 25, blob: 0 },
                    Part::Plain {
                        kind: 8,
                        data: Blob(vec![9; 20]),
                    },
                    Part::Layout {
                        elements: vec![("POSITION".into(), [1, 2, 3, 4, 5, 6])],
                    },
                ],
                name: "a pipeline".into(),
            }],
            signatures: vec![Signature {
                id: 5,
                stride: 12,
                args: vec![[10, 0, 0, 0]],
                root: 0,
            }],
            descriptor_heaps: vec![DescriptorHeap {
                id: 6,
                kind: 1,
                count: 10,
                flags: 1,
                runs: vec![(0, 9, Slot::EMPTY), (9, 1, view())],
            }],
            query_heaps: vec![QueryHeap {
                id: 7,
                kind: 1,
                count: 8,
            }],
            lists: vec![List {
                kind: 0,
                commands: Blob(commands),
            }],
            submits: vec![Submit {
                frame: 0,
                lists: vec![0, MISSING],
                deltas: vec![Delta {
                    res: 2,
                    at: 4096,
                    len: 8192,
                    file: 0,
                }],
                views: vec![(6, 3, view())],
            }],
            contents: vec![
                Content {
                    res: 2,
                    first: 0,
                    count: 3,
                    len: 100,
                    file: ZERO,
                },
                Content {
                    res: 2,
                    first: 3,
                    count: 1,
                    len: 50,
                    file: 10,
                },
            ],
            presents: vec![Present {
                submits: 1,
                res: 2,
                width: 4,
                height: 5,
                format: 28,
                pitch: 256,
                file: 0,
            }],
        }
    }

    /// Sizes the files of [`a_frame`] need.
    pub(crate) const SIZES: Sizes = Sizes {
        contents: 60,
        deltas: 8192,
        shaders: 3,
        present: 1280,
    };

    #[test]
    fn a_frame_comes_back() {
        let frame = a_frame();
        there_and_back(&frame);
        let bytes = frame.to_bytes();
        assert_eq!(Frame::from_bytes(&bytes).unwrap(), frame);
        frame.check(&SIZES).unwrap();
    }

    #[test]
    fn a_truncated_or_corrupt_file_is_refused() {
        let bytes = a_frame().to_bytes();
        // Cut anywhere: refused, no panic.
        for n in 0..bytes.len() {
            assert!(Frame::from_bytes(&bytes[..n]).is_err(), "cut at {n}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(
            Frame::from_bytes(&longer).unwrap_err(),
            Bad::new("bytes after its end")
        );
        let mut other = bytes.clone();
        other[0] = b'X';
        assert_eq!(
            Frame::from_bytes(&other).unwrap_err(),
            Bad::new("it is not a frame capture")
        );
        // Every byte changed in turn: read or refused, never a panic; what is
        // read is checked as a whole.
        for i in 0..bytes.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut corrupt = bytes.clone();
                corrupt[i] ^= flip;
                if let Ok(frame) = Frame::from_bytes(&corrupt) {
                    let _ = frame.check(&SIZES);
                }
            }
        }
    }

    #[test]
    fn other_versions_are_refused() {
        let bytes = a_frame().to_bytes();
        for (version, said) in [(VERSION + 1, "a newer"), (VERSION - 1, "an older")] {
            let mut other = bytes.clone();
            other[8..12].copy_from_slice(&version.to_le_bytes());
            let e = Frame::from_bytes(&other).unwrap_err();
            assert!(e.0.contains(said), "{e}");
        }
    }

    #[test]
    fn what_a_frame_points_at_must_be_there() {
        let frame = a_frame();
        let short = |f: fn(&mut Sizes)| {
            let mut s = SIZES;
            f(&mut s);
            frame.check(&s).is_err()
        };
        assert!(short(|s| s.shaders = 2));
        assert!(short(|s| s.contents = 59));
        assert!(short(|s| s.deltas = 8191));
        assert!(short(|s| s.present = 1279));
        let wrong = |f: fn(&mut Frame)| {
            let mut frame = a_frame();
            f(&mut frame);
            frame.check(&SIZES).is_err()
        };
        assert!(wrong(|f| f.submits[0].lists[0] = 1));
        assert!(wrong(
            |f| f.pipelines[0].parts[1] = Part::Code { kind: 25, blob: 1 }
        ));
        assert!(wrong(|f| f.codes[0].at = u64::MAX));
        assert!(wrong(|f| f.contents[1].len = MOST + 1));
        assert!(wrong(|f| f.submits[0].deltas[0].file = u64::MAX - 1));
        assert!(wrong(|f| f.presents[0].pitch = 1));
        assert!(wrong(|f| f.resources[0].state.clear()));
        assert!(wrong(|f| f.contents[0].count = MOST_SUBRESOURCES + 1));
        assert!(wrong(|f| f.descriptor_heaps[0].runs[1].0 = 10));
        assert!(wrong(
            |f| f.descriptor_heaps[0].runs[1] = (10, 0, Slot::EMPTY)
        ));
        assert!(wrong(|f| f.descriptor_heaps[0].runs[1].2.kind = slot::SRV));
        assert!(wrong(|f| f.descriptor_heaps[0].kind = 2));
        assert!(wrong(|f| f.descriptor_heaps[0].count = 0));
        assert!(wrong(|f| {
            let d = &mut f.resources[1].desc;
            (d.mips, d.depth, d.format) = (u16::MAX, u16::MAX, 45);
        }));
    }

    #[test]
    fn a_frame_is_written_and_opened() {
        let dir = crate::replay::wire::tests::Temp::new("open");
        let frame = a_frame();
        frame.write(&dir.0.join(FRAME)).unwrap();
        assert!(
            Frame::open(&dir.0).is_err(),
            "the files it points into are missing"
        );
        for (name, size) in [
            (CONTENTS, SIZES.contents),
            (DELTAS, SIZES.deltas),
            (SHADERS, SIZES.shaders),
            (PRESENT, SIZES.present),
        ] {
            std::fs::write(dir.0.join(name), vec![0; size as usize]).unwrap();
        }
        assert_eq!(Frame::open(&dir.0).unwrap(), frame);
        std::fs::write(dir.0.join(FRAME), b"JXCAPFRMnothing at all").unwrap();
        assert!(Frame::open(&dir.0).is_err());
    }

    /// A folder of a test's own in the system's temporary folder (never in
    /// the repository), removed when it goes.
    pub(crate) struct Temp(pub std::path::PathBuf);

    impl Temp {
        pub(crate) fn new(what: &str) -> Temp {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("vicity-replay-{what}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Temp(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
