use std::cell::RefCell;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::BOOL;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows_app::Microsoft::UI::Xaml::Controls::SwapChainPanel;
use windows_app::Microsoft::UI::Xaml::Media::ISwapChainPanelNative;

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const BUFFER_COUNT: u32 = 2;

thread_local! {
    static PLAYER: RefCell<Option<Dx12Player>> = RefCell::new(None);
}

pub fn attach(panel: &SwapChainPanel) -> Result<()> {
    let player = Dx12Player::new(panel)?;
    PLAYER.with(|slot| *slot.borrow_mut() = Some(player));
    Ok(())
}

struct Dx12Player {
    _device: ID3D12Device,
    queue: ID3D12CommandQueue,
    swap_chain: IDXGISwapChain3,
    allocator: ID3D12CommandAllocator,
    command_list: ID3D12GraphicsCommandList,
    _descriptor_heap: ID3D12DescriptorHeap,
    buffers: Vec<ID3D12Resource>,
    views: Vec<D3D12_CPU_DESCRIPTOR_HANDLE>,
}

impl Dx12Player {
    fn new(panel: &SwapChainPanel) -> Result<Self> {
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device)?;
            let device = device
                .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;

            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })?;

            let factory: IDXGIFactory2 = CreateDXGIFactory2(0)?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: WIDTH,
                Height: HEIGHT,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: BUFFER_COUNT,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap_chain = factory
                .CreateSwapChainForComposition(&device, &desc, None)?
                .cast::<IDXGISwapChain3>()?;
            let native = panel.cast::<ISwapChainPanelNative>()?;
            native.SetSwapChain(&swap_chain.cast::<IDXGISwapChain>()?)?;

            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let command_list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)?;
            command_list.Close()?;

            let descriptor_heap: ID3D12DescriptorHeap =
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: BUFFER_COUNT,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    NodeMask: 0,
                })?;
            let descriptor_size =
                device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
            let heap_start = descriptor_heap.GetCPUDescriptorHandleForHeapStart();
            let mut buffers = Vec::with_capacity(BUFFER_COUNT as usize);
            let mut views = Vec::with_capacity(BUFFER_COUNT as usize);
            for index in 0..BUFFER_COUNT {
                let buffer: ID3D12Resource = swap_chain.GetBuffer(index)?;
                let view = D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: heap_start.ptr + index as usize * descriptor_size as usize,
                };
                device.CreateRenderTargetView(&buffer, std::ptr::null(), view);
                buffers.push(buffer);
                views.push(view);
            }

            let mut player = Self {
                _device: device,
                queue,
                swap_chain,
                allocator,
                command_list,
                _descriptor_heap: descriptor_heap,
                buffers,
                views,
            };
            player.clear_and_present()?;
            Ok(player)
        }
    }

    fn clear_and_present(&mut self) -> Result<()> {
        unsafe {
            self.allocator.Reset()?;
            self.command_list.Reset(&self.allocator, None)?;
            let index = self.swap_chain.GetCurrentBackBufferIndex() as usize;
            let buffer = self.buffers[index].clone();
            let view = self.views[index];

            self.command_list.ResourceBarrier(&[transition(
                &buffer,
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            self.command_list
                .OMSetRenderTargets(1, &view, BOOL(0), std::ptr::null());
            let color = [0.02f32, 0.03, 0.06, 1.0];
            self.command_list
                .ClearRenderTargetView(view, color.as_ptr(), &[]);
            self.command_list.ResourceBarrier(&[transition(
                &buffer,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            )]);
            self.command_list.Close()?;
            self.queue
                .ExecuteCommandLists(&[Some(self.command_list.cast::<ID3D12CommandList>()?)]);
            self.swap_chain.Present(1, 0)?;
            Ok(())
        }
    }
}

fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: Some(resource.clone()),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}
