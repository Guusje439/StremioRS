use crate::dx12::Dx12SwapChain;
pub use crate::mpv::MediaTrack;
use crate::mpv::MpvPlayer;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::{IInspectable, IUnknown, Interface, Result, HSTRING};
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Media::Core::MediaSource;
use windows::Media::MediaPlaybackType;
use windows::Media::Playback::{
    MediaPlaybackState, MediaPlayer, MediaPlayerAudioCategory, MediaPlayerFailedEventArgs,
};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Resource, D3D11_BIND_RENDER_TARGET,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
};
use windows::Win32::Graphics::Direct3D11on12::{
    D3D11On12CreateDevice, ID3D11On12Device, D3D11_RESOURCE_FLAGS,
};
use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATE_PRESENT;
use windows::Win32::Graphics::Dxgi::{IDXGISurface, IDXGISwapChain3, DXGI_MATRIX_3X2_F};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
use windows_app::Microsoft::UI::Xaml::Controls::SwapChainPanel;

const TICKS_PER_SECOND: i64 = 10_000_000;

enum ActivePlayer {
    Mpv(MpvPlayer),
    MediaFoundation(Dx12VideoPlayer),
}

thread_local! {
    static NATIVE_PLAYER: RefCell<Option<ActivePlayer>> = RefCell::new(None);
}

/// Zero-copy DirectX 12 frame sink backed by `IDXGISwapChain3` backbuffers wrapped via `ID3D11On12Device`
/// so Windows Media Foundation can copy GPU-decoded video frames directly onto the DirectX 12 command queue.
struct Dx12FrameSink {
    swap_chain: IDXGISwapChain3,
    d3d11on12: ID3D11On12Device,
    d3d11_context: ID3D11DeviceContext,
    wrapped_buffers: Vec<[Option<ID3D11Resource>; 1]>,
    surfaces: Vec<IDirect3DSurface>,
}

// SAFETY: The D3D11On12 device runs with `ID3D11Multithread::SetMultithreadProtected(true)` over our
// thread-safe DirectX 12 `ID3D12CommandQueue`, and DXGI / WinRT `IDirect3DSurface` interfaces are agile.
unsafe impl Send for Dx12FrameSink {}

impl Dx12FrameSink {
    fn copy_and_present(&self, mp: &MediaPlayer) {
        unsafe {
            let index = self.swap_chain.GetCurrentBackBufferIndex() as usize;
            let Some(resources) = self.wrapped_buffers.get(index) else {
                return;
            };
            let Some(surface) = self.surfaces.get(index) else {
                return;
            };

            self.d3d11on12.AcquireWrappedResources(resources);
            let copied = mp.CopyFrameToVideoSurface(surface).is_ok();
            self.d3d11on12.ReleaseWrappedResources(resources);
            if copied {
                // Flush directly onto the DirectX 12 queue and present with SyncInterval=0 so
                // Media Foundation's paced video clock never stalls waiting for VSync while DWM
                // composes the FLIP_DISCARD swap chain tear-free.
                self.d3d11_context.Flush();
                let _ = self.swap_chain.Present(0, 0);
            }
        }
    }
}

struct Dx12VideoPlayer {
    dx12: Dx12SwapChain,
    _d3d11_device: ID3D11Device,
    media_player: MediaPlayer,
    current_url: String,
    muted: bool,
}

impl Dx12VideoPlayer {
    fn create(panel: &SwapChainPanel) -> Result<Self> {
        // 1. Create the primary DirectX 12 device, direct command queue, and composition IDXGISwapChain3.
        let dx12 = Dx12SwapChain::new(panel)?;

        unsafe {
            // 2. Attach a zero-copy D3D11On12 interop bridge onto our DirectX 12 device & command queue
            //    so WinRT MediaPlayer::CopyFrameToVideoSurface writes straight into our DX12 backbuffers.
            let mut d3d11_device: Option<ID3D11Device> = None;
            let mut d3d11_context: Option<ID3D11DeviceContext> = None;
            let queues = [Some(dx12.queue.cast::<IUnknown>()?)];
            let feature_levels = [D3D_FEATURE_LEVEL_11_0];
            D3D11On12CreateDevice(
                &dx12.device,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
                &feature_levels,
                &queues,
                0,
                &mut d3d11_device,
                &mut d3d11_context,
                std::ptr::null_mut(),
            )?;

            let d3d11_device = d3d11_device
                .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
            let d3d11_context = d3d11_context
                .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;

            if let Ok(mt) = d3d11_device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(BOOL(1));
            }

            let d3d11on12: ID3D11On12Device = d3d11_device.cast()?;
            let flags = D3D11_RESOURCE_FLAGS {
                BindFlags: D3D11_BIND_RENDER_TARGET.0,
                ..Default::default()
            };

            let mut wrapped_buffers = Vec::with_capacity(dx12.buffers.len());
            let mut surfaces = Vec::with_capacity(dx12.buffers.len());
            for backbuffer in &dx12.buffers {
                let mut wrapped: Option<ID3D11Resource> = None;
                d3d11on12.CreateWrappedResource(
                    backbuffer,
                    &flags,
                    D3D12_RESOURCE_STATE_PRESENT,
                    D3D12_RESOURCE_STATE_PRESENT,
                    &mut wrapped,
                )?;
                let wrapped = wrapped.ok_or_else(|| {
                    windows::core::Error::from(windows::Win32::Foundation::E_FAIL)
                })?;
                let dxgi_surface: IDXGISurface = wrapped.cast()?;
                let winrt_surface = CreateDirect3D11SurfaceFromDXGISurface(&dxgi_surface)?
                    .cast::<IDirect3DSurface>()?;
                wrapped_buffers.push([Some(wrapped)]);
                surfaces.push(winrt_surface);
            }

            let media_player = MediaPlayer::new()?;
            let _ = media_player.SetAudioCategory(MediaPlayerAudioCategory::Movie);
            let _ = media_player.SetIsMuted(false);
            let _ = media_player.SetVolume(1.0);
            media_player.SetIsVideoFrameServerEnabled(true)?;
            media_player.SetAutoPlay(true)?;

            let sink = Dx12FrameSink {
                swap_chain: dx12.swap_chain.clone(),
                d3d11on12,
                d3d11_context,
                wrapped_buffers,
                surfaces,
            };
            let frame_handler =
                TypedEventHandler::<MediaPlayer, IInspectable>::new(move |sender, _args| {
                    if let Some(mp) = sender {
                        sink.copy_and_present(mp);
                    }
                    Ok(())
                });
            media_player.VideoFrameAvailable(&frame_handler)?;

            let failed_handler = TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(
                move |_sender, args| {
                    if let Some(args) = args {
                        let msg = args
                            .ErrorMessage()
                            .map(|m| m.to_string_lossy())
                            .unwrap_or_default();
                        let code = args.ExtendedErrorCode().map(|hr| hr.0).unwrap_or_default();
                        tracing::warn!("Media playback error (0x{:08x}): {}", code, msg);
                    }
                    Ok(())
                },
            );
            let _ = media_player.MediaFailed(&failed_handler);

            Ok(Self {
                dx12,
                _d3d11_device: d3d11_device,
                media_player,
                current_url: String::new(),
                muted: false,
            })
        }
    }

    fn load_and_play(
        &mut self,
        url: &str,
        title: &str,
        poster_url: Option<&str>,
        resume_seconds: Option<f64>,
    ) -> Result<()> {
        if self.current_url == url {
            let _ = self.media_player.Play();
            return Ok(());
        }
        if let Some(sec) = resume_seconds.filter(|s| *s >= 5.0) {
            let sought = Arc::new(AtomicBool::new(false));
            let opened_handler =
                TypedEventHandler::<MediaPlayer, IInspectable>::new(move |sender, _args| {
                    if !sought.swap(true, Ordering::SeqCst) {
                        if let Some(mp) = sender {
                            if let Ok(session) = mp.PlaybackSession() {
                                let target = (sec * TICKS_PER_SECOND as f64) as i64;
                                let _ = session.SetPosition(TimeSpan { Duration: target });
                            }
                        }
                    }
                    Ok(())
                });
            let _ = self.media_player.MediaOpened(&opened_handler);
        }
        let uri = Uri::CreateUri(&HSTRING::from(url))?;
        let source = MediaSource::CreateFromUri(&uri)?;
        self.media_player.SetSource(&source)?;
        self.update_smtc(title, poster_url);
        self.media_player.Play()?;
        self.current_url = url.to_string();
        tracing::info!("Started native hardware-accelerated playback: {title}");
        Ok(())
    }

    fn update_smtc(&self, title: &str, poster_url: Option<&str>) {
        if let Ok(smtc) = self.media_player.SystemMediaTransportControls() {
            let _ = smtc.SetIsEnabled(true);
            let _ = smtc.SetIsPlayEnabled(true);
            let _ = smtc.SetIsPauseEnabled(true);
            if let Ok(updater) = smtc.DisplayUpdater() {
                let _ = updater.SetType(MediaPlaybackType::Video);
                if let Ok(props) = updater.VideoProperties() {
                    let _ = props.SetTitle(&HSTRING::from(title));
                    let _ = props.SetSubtitle(&HSTRING::from("StremioRS"));
                }
                if let Some(poster) = poster_url {
                    if let Ok(uri) = Uri::CreateUri(&HSTRING::from(poster)) {
                        if let Ok(thumb) = RandomAccessStreamReference::CreateFromUri(&uri) {
                            let _ = updater.SetThumbnail(&thumb);
                        }
                    }
                }
                let _ = updater.Update();
            }
        }
    }
}

pub fn attach_and_play(
    panel: &SwapChainPanel,
    parent_hwnd: Option<HWND>,
    url: &str,
    title: &str,
    poster_url: Option<&str>,
    resume_seconds: Option<f64>,
) -> Result<()> {
    NATIVE_PLAYER.with(|slot| {
        let mut guard = slot.borrow_mut();
        if let Some(existing) = guard.take() {
            if let ActivePlayer::MediaFoundation(mf) = existing {
                let _ = mf.media_player.Pause();
                let _ = mf.media_player.Close();
            }
        }
        if let Some(hwnd) = parent_hwnd {
            match MpvPlayer::try_create(hwnd, url, title, resume_seconds, 111.0, 112.0) {
                Ok(Some(mpv)) => {
                    *guard = Some(ActivePlayer::Mpv(mpv));
                    return Ok(());
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!("libmpv unavailable ({err}); using Media Foundation fallback");
                }
            }
        }
        let mut player = Dx12VideoPlayer::create(panel)?;
        player.load_and_play(url, title, poster_url, resume_seconds)?;
        *guard = Some(ActivePlayer::MediaFoundation(player));
        Ok(())
    })
}

pub fn toggle_play_pause() -> bool {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(active) = guard.as_ref() else {
            return false;
        };
        match active {
            ActivePlayer::Mpv(mpv) => mpv.toggle_play_pause(),
            ActivePlayer::MediaFoundation(player) => {
                let is_playing = player
                    .media_player
                    .PlaybackSession()
                    .and_then(|s| s.PlaybackState())
                    .map(|st| st == MediaPlaybackState::Playing)
                    .unwrap_or(false);
                if is_playing {
                    let _ = player.media_player.Pause();
                    false
                } else {
                    let _ = player.media_player.Play();
                    true
                }
            }
        }
    })
}

pub fn seek_relative(delta_seconds: i64) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(active) = guard.as_ref() else {
            return;
        };
        match active {
            ActivePlayer::Mpv(mpv) => mpv.seek_relative(delta_seconds),
            ActivePlayer::MediaFoundation(player) => {
                if let Ok(session) = player.media_player.PlaybackSession() {
                    if let Ok(pos) = session.Position() {
                        let target = (pos.Duration + delta_seconds * TICKS_PER_SECOND).max(0);
                        let _ = session.SetPosition(TimeSpan { Duration: target });
                    }
                }
            }
        }
    });
}

pub fn seek_to_seconds(seconds: f64) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(active) = guard.as_ref() else {
            return;
        };
        match active {
            ActivePlayer::Mpv(mpv) => mpv.seek_to_seconds(seconds),
            ActivePlayer::MediaFoundation(player) => {
                if let Ok(session) = player.media_player.PlaybackSession() {
                    let target = (seconds.max(0.0) * TICKS_PER_SECOND as f64) as i64;
                    let _ = session.SetPosition(TimeSpan { Duration: target });
                }
            }
        }
    });
}

pub fn set_volume(volume: f64) {
    NATIVE_PLAYER.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(active) = guard.as_mut() else {
            return;
        };
        match active {
            ActivePlayer::Mpv(mpv) => mpv.set_volume(volume),
            ActivePlayer::MediaFoundation(player) => {
                let clamped = volume.clamp(0.0, 1.0);
                if clamped > 0.0 && player.muted {
                    player.muted = false;
                    let _ = player.media_player.SetIsMuted(false);
                }
                let _ = player.media_player.SetVolume(clamped);
            }
        }
    });
}

/// Returns `(position_seconds, duration_seconds, is_playing)` for live Windows 11 player UI updates.
pub fn playback_progress() -> Option<(f64, f64, bool)> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let active = guard.as_ref()?;
        match active {
            ActivePlayer::Mpv(mpv) => mpv.playback_progress(),
            ActivePlayer::MediaFoundation(player) => {
                let session = player.media_player.PlaybackSession().ok()?;
                let pos = session.Position().ok()?.Duration.max(0) as f64 / TICKS_PER_SECOND as f64;
                let dur = session
                    .NaturalDuration()
                    .ok()
                    .map(|d| d.Duration.max(0) as f64 / TICKS_PER_SECOND as f64)
                    .unwrap_or(0.0);
                let is_playing = session
                    .PlaybackState()
                    .map(|st| st == MediaPlaybackState::Playing)
                    .unwrap_or(false);
                Some((pos, dur, is_playing))
            }
        }
    })
}

pub fn toggle_mute() -> bool {
    NATIVE_PLAYER.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(active) = guard.as_mut() else {
            return false;
        };
        match active {
            ActivePlayer::Mpv(mpv) => mpv.toggle_mute(),
            ActivePlayer::MediaFoundation(player) => {
                player.muted = !player.muted;
                let _ = player.media_player.SetIsMuted(player.muted);
                player.muted
            }
        }
    })
}

pub fn update_viewport(width: f64, height: f64, scale_x: f32, scale_y: f32) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(active) = guard.as_ref() else {
            return;
        };
        match active {
            ActivePlayer::Mpv(mpv) => mpv.update_bounds(),
            ActivePlayer::MediaFoundation(player) => {
                if width <= 1.0 || height <= 1.0 {
                    return;
                }
                // DXGI composition swap chain maps backbuffer pixels to SwapChainPanel coordinates via matrix transform.
                let sx = (width as f32 * scale_x.max(1.0)) / crate::dx12::WIDTH as f32;
                let sy = (height as f32 * scale_y.max(1.0)) / crate::dx12::HEIGHT as f32;
                // Preserve 16:9 aspect ratio and center letterbox/pillarbox inside the panel.
                let uniform = sx.min(sy).max(0.01);
                let rendered_w = crate::dx12::WIDTH as f32 * uniform;
                let rendered_h = crate::dx12::HEIGHT as f32 * uniform;
                let panel_w = width as f32 * scale_x.max(1.0);
                let panel_h = height as f32 * scale_y.max(1.0);
                let offset_x = ((panel_w - rendered_w) * 0.5).max(0.0);
                let offset_y = ((panel_h - rendered_h) * 0.5).max(0.0);
                let matrix = DXGI_MATRIX_3X2_F {
                    _11: uniform / scale_x.max(1.0),
                    _12: 0.0,
                    _21: 0.0,
                    _22: uniform / scale_y.max(1.0),
                    _31: offset_x / scale_x.max(1.0),
                    _32: offset_y / scale_y.max(1.0),
                };
                unsafe {
                    let _ = player.dx12.swap_chain.SetMatrixTransform(&matrix);
                }
            }
        }
    });
}

pub fn audio_tracks() -> Vec<MediaTrack> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        match guard.as_ref() {
            Some(ActivePlayer::Mpv(mpv)) => mpv.audio_tracks(),
            _ => Vec::new(),
        }
    })
}

pub fn subtitle_tracks() -> Vec<MediaTrack> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        match guard.as_ref() {
            Some(ActivePlayer::Mpv(mpv)) => mpv.subtitle_tracks(),
            _ => Vec::new(),
        }
    })
}

pub fn select_audio_track(track_id: i64) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        if let Some(ActivePlayer::Mpv(mpv)) = guard.as_ref() {
            mpv.select_audio_track(track_id);
        }
    });
}

pub fn select_subtitle_track(track_id: Option<i64>) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        if let Some(ActivePlayer::Mpv(mpv)) = guard.as_ref() {
            mpv.select_subtitle_track(track_id);
        }
    });
}

pub fn add_external_subtitle(url: &str, title: &str, lang: &str) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        if let Some(ActivePlayer::Mpv(mpv)) = guard.as_ref() {
            mpv.add_external_subtitle(url, title, lang);
        }
    });
}

pub fn shutdown() {
    NATIVE_PLAYER.with(|slot| {
        if let Some(active) = slot.borrow_mut().take() {
            if let ActivePlayer::MediaFoundation(player) = active {
                let _ = player.media_player.Pause();
                let _ = player.media_player.Close();
            }
        }
    });
}
