//! A frame recorded through D3D12 calls as the host layer makes them, and
//! run again by the replayer. It needs a D3D12 device (a card), so it is
//! ignored unless asked for:
//! `cargo test -p vicity-gpu --features replay --test replay -- --ignored`.
//!
//! What it draws is made here (no game data); the capture goes to the
//! system's temporary folder and is removed.

#![cfg(feature = "replay")]

use vicity_gpu::replay::play::{self, Options};
use vicity_gpu::replay::record::{self, At, Settings};
use vicity_gpu::replay::wire::Frame;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

const SIZE: u32 = 64;
const PITCH: u32 = SIZE * 4;

fn texture(flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(SIZE),
        Height: SIZE,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: flags,
        ..Default::default()
    }
}

fn transition(
    res: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier never releases.
                pResource: unsafe { std::mem::transmute_copy(res) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
        ..Default::default()
    }
}

/// A layout barrier of the whole texture `res`.
fn layout(
    res: &ID3D12Resource,
    before: (
        D3D12_BARRIER_LAYOUT,
        D3D12_BARRIER_SYNC,
        D3D12_BARRIER_ACCESS,
    ),
    after: (
        D3D12_BARRIER_LAYOUT,
        D3D12_BARRIER_SYNC,
        D3D12_BARRIER_ACCESS,
    ),
) -> D3D12_TEXTURE_BARRIER {
    D3D12_TEXTURE_BARRIER {
        SyncBefore: before.1,
        SyncAfter: after.1,
        AccessBefore: before.2,
        AccessAfter: after.2,
        LayoutBefore: before.0,
        LayoutAfter: after.0,
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(res) },
        Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE {
            IndexOrFirstMipLevel: u32::MAX,
            ..Default::default()
        },
        Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
    }
}

fn sub(res: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: as above.
        pResource: unsafe { std::mem::transmute_copy(res) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    }
}

#[test]
#[ignore = "needs a D3D12 device"]
fn a_frame_is_recorded_and_replayed() {
    let folder = std::env::temp_dir().join(format!("vicity-replay-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: plain creation.
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }
        .expect("a D3D12 device");
    let device = device.expect("a device");
    let mut o12 = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
    // SAFETY: a feature structure of its size.
    let barriers = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS12,
            (&raw mut o12).cast(),
            size_of_val(&o12) as u32,
        )
    };
    if barriers.is_err() || !o12.EnhancedBarriersSupported.as_bool() {
        eprintln!("no enhanced barriers on this card: nothing tested");
        return;
    }
    let settings = Settings {
        folder: folder.clone(),
        at: At::Frame(2),
        frames: 1,
        always: false,
    };
    record::start(settings, &device).expect("the recorder");
    let device10: ID3D12Device10 = device.cast().expect("ID3D12Device10");
    let default = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let upload = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    // SAFETY: plain creation and recording on objects made here; each list
    // has run before its allocator is reset.
    unsafe {
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                ..Default::default()
            })
            .unwrap();
        let allocator: ID3D12CommandAllocator = device
            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
            .unwrap();
        // Made closed, as the layer makes its lists.
        let list: ID3D12GraphicsCommandList7 = device
            .cast::<ID3D12Device4>()
            .unwrap()
            .CreateCommandList1(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                D3D12_COMMAND_LIST_FLAG_NONE,
            )
            .unwrap();
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        // Drawn into: made in a layout, as the layer makes the title's.
        let mut target: Option<ID3D12Resource> = None;
        let plain = texture(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let desc1 = D3D12_RESOURCE_DESC1 {
            Dimension: plain.Dimension,
            Width: plain.Width,
            Height: plain.Height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: plain.Format,
            SampleDesc: plain.SampleDesc,
            Flags: plain.Flags,
            ..Default::default()
        };
        device10
            .CreateCommittedResource3(
                &default,
                D3D12_HEAP_FLAG_NONE,
                &desc1,
                D3D12_BARRIER_LAYOUT_RENDER_TARGET,
                None,
                None::<&ID3D12ProtectedResourceSession>,
                Some(&[DXGI_FORMAT_R8G8B8A8_UNORM_SRGB]),
                &mut target,
            )
            .unwrap();
        let target = target.unwrap();
        // Shown, and a still picture filled before the frame (its contents
        // are captured): made in a state.
        let (mut shown, mut still) = (None::<ID3D12Resource>, None::<ID3D12Resource>);
        for t in [&mut shown, &mut still] {
            device
                .CreateCommittedResource(
                    &default,
                    D3D12_HEAP_FLAG_NONE,
                    &texture(D3D12_RESOURCE_FLAG_NONE),
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    t,
                )
                .unwrap();
        }
        let (shown, still) = (shown.unwrap(), still.unwrap());
        let mut pattern: Option<ID3D12Resource> = None;
        let bytes = u64::from(PITCH * SIZE);
        let buffer = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        device
            .CreateCommittedResource(
                &upload,
                D3D12_HEAP_FLAG_NONE,
                &buffer,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut pattern,
            )
            .unwrap();
        let pattern = pattern.unwrap();
        let mut at = std::ptr::null_mut();
        pattern.Map(0, None, Some(&mut at)).unwrap();
        for i in 0..bytes as usize {
            *at.cast::<u8>().add(i) = (i * 7 % 251) as u8;
        }
        let rtvs: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: 1,
                ..Default::default()
            })
            .unwrap();
        let rtv = rtvs.GetCPUDescriptorHandleForHeapStart();
        device.CreateRenderTargetView(&target, None, rtv);
        let mut value = 0;
        let mut run = |record: &dyn Fn(&ID3D12GraphicsCommandList7)| {
            allocator.Reset().unwrap();
            list.Reset(&allocator, None).unwrap();
            record(&list);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            value += 1;
            queue.Signal(&fence, value).unwrap();
            fence
                .SetEventOnCompletion(value, HANDLE::default())
                .unwrap();
        };
        run(&|l| {
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    Width: SIZE,
                    Height: SIZE,
                    Depth: 1,
                    RowPitch: PITCH,
                },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&pattern),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: footprint,
                },
            };
            l.CopyTextureRegion(&sub(&still), 0, 0, 0, &from, None);
        });
        let target_drawn = (
            D3D12_BARRIER_LAYOUT_RENDER_TARGET,
            D3D12_BARRIER_SYNC_RENDER_TARGET,
            D3D12_BARRIER_ACCESS_RENDER_TARGET,
        );
        let target_read = (
            D3D12_BARRIER_LAYOUT_COPY_SOURCE,
            D3D12_BARRIER_SYNC_COPY,
            D3D12_BARRIER_ACCESS_COPY_SOURCE,
        );
        let half = |left: u32| D3D12_BOX {
            left,
            top: 0,
            front: 0,
            right: left + SIZE / 2,
            bottom: SIZE,
            back: 1,
        };
        for frame in 0..10 {
            run(&|l| {
                l.ClearRenderTargetView(rtv, &[0.25, 0.5, 0.75, 1.0], None);
                let to_read = [layout(&target, target_drawn, target_read)];
                l.Barrier(&[D3D12_BARRIER_GROUP {
                    Type: D3D12_BARRIER_TYPE_TEXTURE,
                    NumBarriers: 1,
                    Anonymous: D3D12_BARRIER_GROUP_0 {
                        pTextureBarriers: to_read.as_ptr(),
                    },
                }]);
                l.ResourceBarrier(&[transition(
                    &shown,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )]);
                l.CopyTextureRegion(&sub(&shown), 0, 0, 0, &sub(&target), Some(&half(0)));
                l.CopyTextureRegion(
                    &sub(&shown),
                    SIZE / 2,
                    0,
                    0,
                    &sub(&still),
                    Some(&half(SIZE / 2)),
                );
                l.ResourceBarrier(&[transition(
                    &shown,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_COMMON,
                )]);
                let back = [layout(&target, target_read, target_drawn)];
                l.Barrier(&[D3D12_BARRIER_GROUP {
                    Type: D3D12_BARRIER_TYPE_TEXTURE,
                    NumBarriers: 1,
                    Anonymous: D3D12_BARRIER_GROUP_0 {
                        pTextureBarriers: back.as_ptr(),
                    },
                }]);
            });
            record::present(&shown, D3D12_RESOURCE_STATE_COMMON);
            if record::finished().is_some() {
                eprintln!("captured after {} frames", frame + 1);
                break;
            }
        }
    }
    let capture = record::finished().expect("a frame was captured");
    let frame = Frame::open(&capture).expect("the capture reads back");
    assert!(
        frame
            .resources
            .iter()
            .any(|r| r.layouts && r.castable == [DXGI_FORMAT_R8G8B8A8_UNORM_SRGB.0])
    );
    assert!(!frame.contents.is_empty(), "the still picture's contents");
    let options = Options {
        loops: 3,
        ..Default::default()
    };
    let report = play::replay(&capture, &options).expect("the replay");
    eprintln!("{}", report.text("the replay"));
    assert_eq!(report.frame_ms.len(), 3);
    assert_eq!(
        report.picture.map(|p| p.1),
        Some(true),
        "the same picture as presented"
    );
    record::unhook(&device);
    let _ = std::fs::remove_dir_all(&folder);
}
