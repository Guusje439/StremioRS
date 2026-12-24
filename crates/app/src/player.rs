use crate::dx12::Dx12SwapChain;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use stremio_core_rs::{active_cue_text, display_language_name, fetch_subtitle_cues, SubtitleCue};
use windows::core::{IInspectable, IUnknown, Interface, Result, HSTRING};
use windows::Foundation::Collections::IVectorChangedEventArgs;
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Media::Core::{
    CodecCategory, CodecKind, CodecQuery, CodecSubtypes, MediaDecoderStatus, MediaSource,
    TimedMetadataKind, TimedTextCue,
};
use windows::Media::MediaPlaybackType;
use windows::Media::Playback::{
    MediaPlaybackItem, MediaPlaybackState, MediaPlayer, MediaPlayerAudioCategory,
    MediaPlayerFailedEventArgs, TimedMetadataTrackPresentationMode,
};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::BOOL;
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
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_app::Microsoft::UI::Xaml::Controls::SwapChainPanel;

const TICKS_PER_SECOND: i64 = 10_000_000;
const MF_VIDEO_FORMAT_AV1_GUID: &str = "{31305641-0000-0010-8000-00AA00389B71}";

pub const MS_STORE_HEVC_URL: &str = "ms-windows-store://pdp/?ProductId=9nmzlz57r3t7";
pub const MS_STORE_HEVC_OEM_URL: &str = "ms-windows-store://pdp/?ProductId=9n4wgh0z6vhq";
pub const MS_STORE_DOLBY_URL: &str = "ms-windows-store://pdp/?ProductId=9n0866fs04w8";
pub const MS_STORE_AV1_URL: &str = "ms-windows-store://pdp/?ProductId=9mvzqvxjbq9v";

#[derive(Debug, Clone)]
pub struct MediaTrack {
    pub id: i64,
    pub label: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodecSupport {
    pub checked: bool,
    pub hevc: bool,
    pub ac3: bool,
    pub eac3: bool,
    pub av1: bool,
}

impl CodecSupport {
    pub fn dolby_audio(&self) -> bool {
        self.ac3 || self.eac3
    }

    pub fn missing_required_codecs(&self) -> bool {
        self.checked && (!self.hevc || !self.dolby_audio())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamCodecWarning {
    pub missing_hevc: bool,
    pub missing_audio_codec: bool,
    pub unsupported_video_codec: Option<String>,
    pub unsupported_audio_codec: Option<String>,
    pub error_message: Option<String>,
}

impl StreamCodecWarning {
    pub fn is_active(&self) -> bool {
        self.missing_hevc
            || self.missing_audio_codec
            || self.unsupported_video_codec.is_some()
            || self.unsupported_audio_codec.is_some()
            || self.error_message.is_some()
    }
}

#[derive(Default)]
struct ExternalSubtitleState {
    active_url: Option<String>,
    cues: Vec<SubtitleCue>,
}

static RUNTIME_HANDLE: OnceLock<tokio::runtime::Handle> = OnceLock::new();
static CODEC_SUPPORT: OnceLock<Mutex<CodecSupport>> = OnceLock::new();
static STREAM_WARNING: OnceLock<Mutex<StreamCodecWarning>> = OnceLock::new();
static EXTERNAL_SUBS: OnceLock<Mutex<ExternalSubtitleState>> = OnceLock::new();

thread_local! {
    static NATIVE_PLAYER: RefCell<Option<Dx12VideoPlayer>> = RefCell::new(None);
}

fn codec_cache() -> &'static Mutex<CodecSupport> {
    CODEC_SUPPORT.get_or_init(|| Mutex::new(CodecSupport::default()))
}

fn warning_cache() -> &'static Mutex<StreamCodecWarning> {
    STREAM_WARNING.get_or_init(|| Mutex::new(StreamCodecWarning::default()))
}

fn external_subs_cache() -> &'static Mutex<ExternalSubtitleState> {
    EXTERNAL_SUBS.get_or_init(|| Mutex::new(ExternalSubtitleState::default()))
}

pub fn set_runtime(handle: tokio::runtime::Handle) {
    let _ = RUNTIME_HANDLE.set(handle);
}

/// Runs a non-blocking background Windows Media Foundation `CodecQuery` probe on an MTA thread
/// so WinUI 3 startup is never delayed or deadlocked.
pub fn probe_system_codecs() {
    std::thread::Builder::new()
        .name("stremio-codec-probe".to_string())
        .spawn(|| {
            let support = query_windows_codecs_on_mta();
            if let Ok(mut guard) = codec_cache().lock() {
                *guard = support;
            }
            tracing::info!(
                "Windows 11 Media Foundation codecs: HEVC={}, AC-3={}, E-AC-3={}, AV1={}",
                support.hevc,
                support.ac3,
                support.eac3,
                support.av1
            );
        })
        .ok();
}

/// Synchronously re-probes installed Windows 11 codecs on a short-lived MTA thread (safe from STA).
pub fn recheck_codecs() -> CodecSupport {
    let support = std::thread::Builder::new()
        .name("stremio-codec-recheck".to_string())
        .spawn(query_windows_codecs_on_mta)
        .ok()
        .and_then(|h| h.join().ok())
        .unwrap_or_else(codec_support);
    if let Ok(mut guard) = codec_cache().lock() {
        *guard = support;
    }
    support
}

pub fn codec_support() -> CodecSupport {
    let cached = codec_cache()
        .lock()
        .map(|g| *g)
        .unwrap_or_else(|_| CodecSupport::default());
    if cached.checked {
        cached
    } else {
        recheck_codecs()
    }
}

pub fn current_stream_warning() -> StreamCodecWarning {
    warning_cache()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn query_windows_codecs_on_mta() -> CodecSupport {
    let mut support = CodecSupport {
        checked: true,
        hevc: false,
        ac3: false,
        eac3: false,
        av1: false,
    };

    unsafe {
        let init_ok = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
        if let Ok(query) = CodecQuery::new() {
            if let Ok(subtype) = CodecSubtypes::VideoFormatHevc() {
                support.hevc = has_decoder(&query, CodecKind::Video, &subtype);
            }
            if let Ok(subtype) = CodecSubtypes::AudioFormatDolbyAC3() {
                support.ac3 = has_decoder(&query, CodecKind::Audio, &subtype);
            }
            if let Ok(subtype) = CodecSubtypes::AudioFormatDolbyDDPlus() {
                support.eac3 = has_decoder(&query, CodecKind::Audio, &subtype);
            }
            let av1_subtype = HSTRING::from(MF_VIDEO_FORMAT_AV1_GUID);
            support.av1 = has_decoder(&query, CodecKind::Video, &av1_subtype);
        }
        if init_ok {
            RoUninitialize();
        }
    }
    support
}

fn has_decoder(query: &CodecQuery, kind: CodecKind, subtype: &HSTRING) -> bool {
    query
        .FindAllAsync(kind, CodecCategory::Decoder, subtype)
        .and_then(|op| op.get())
        .and_then(|list| list.Size())
        .map(|count| count > 0)
        .unwrap_or(false)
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
    playback_item: Option<MediaPlaybackItem>,
    current_url: String,
    muted: bool,
}

impl Dx12VideoPlayer {
    fn create(panel: &SwapChainPanel) -> Result<Self> {
        let dx12 = Dx12SwapChain::new(panel)?;

        unsafe {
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
                        let codecs = codec_support();
                        if let Ok(mut w) = warning_cache().lock() {
                            if !codecs.hevc {
                                w.missing_hevc = true;
                            }
                            let detail = if msg.trim().is_empty() {
                                format!(
                                    "Windows Media Foundation could not decode this stream (0x{code:08x})."
                                )
                            } else {
                                format!("{msg} (0x{code:08x})")
                            };
                            w.error_message = Some(detail);
                        }
                    }
                    Ok(())
                },
            );
            let _ = media_player.MediaFailed(&failed_handler);

            Ok(Self {
                dx12,
                _d3d11_device: d3d11_device,
                media_player,
                playback_item: None,
                current_url: String::new(),
                muted: false,
            })
        }
    }

    fn load_and_play(
        &mut self,
        url: &str,
        title: &str,
        stream_hint: &str,
        poster_url: Option<&str>,
        resume_seconds: Option<f64>,
    ) -> Result<()> {
        if self.current_url == url {
            let _ = self.media_player.Play();
            return Ok(());
        }

        clear_external_subtitles();
        let initial_warning = initial_warning_from_hint(stream_hint, codec_support());
        if let Ok(mut w) = warning_cache().lock() {
            *w = initial_warning;
        }

        let uri = Uri::CreateUri(&HSTRING::from(url))?;
        let source = MediaSource::CreateFromUri(&uri)?;
        let item = MediaPlaybackItem::Create(&source)?;

        let item_for_audio = item.clone();
        let audio_changed = TypedEventHandler::<MediaPlaybackItem, IVectorChangedEventArgs>::new(
            move |_sender, _args| {
                inspect_item_codecs(&item_for_audio);
                Ok(())
            },
        );
        let _ = item.AudioTracksChanged(&audio_changed);

        let item_for_video = item.clone();
        let video_changed = TypedEventHandler::<MediaPlaybackItem, IVectorChangedEventArgs>::new(
            move |_sender, _args| {
                inspect_item_codecs(&item_for_video);
                Ok(())
            },
        );
        let _ = item.VideoTracksChanged(&video_changed);

        let item_for_open = item.clone();
        let resume_target = resume_seconds.filter(|s| *s >= 5.0);
        let sought = Arc::new(AtomicBool::new(false));
        let opened_handler =
            TypedEventHandler::<MediaPlayer, IInspectable>::new(move |sender, _args| {
                inspect_item_codecs(&item_for_open);
                if let Some(sec) = resume_target {
                    if !sought.swap(true, Ordering::SeqCst) {
                        if let Some(mp) = sender {
                            if let Ok(session) = mp.PlaybackSession() {
                                let target = (sec * TICKS_PER_SECOND as f64) as i64;
                                let _ = session.SetPosition(TimeSpan { Duration: target });
                            }
                        }
                    }
                }
                Ok(())
            });
        let _ = self.media_player.MediaOpened(&opened_handler);

        self.media_player.SetSource(&item)?;
        self.playback_item = Some(item);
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

fn initial_warning_from_hint(stream_hint: &str, codecs: CodecSupport) -> StreamCodecWarning {
    let lower = stream_hint.to_ascii_lowercase();
    let mentions_hevc = lower.contains("hevc")
        || lower.contains("x265")
        || lower.contains("h265")
        || lower.contains("h.265");
    let mentions_dolby = lower.contains("ac3")
        || lower.contains("ac-3")
        || lower.contains("eac3")
        || lower.contains("ddp")
        || lower.contains("dd5.1")
        || lower.contains("dd+")
        || lower.contains("atmos")
        || lower.contains("dts")
        || lower.contains("truehd");

    let mut warning = StreamCodecWarning::default();
    if mentions_hevc && codecs.checked && !codecs.hevc {
        warning.missing_hevc = true;
        warning.unsupported_video_codec = Some("HEVC (H.265)".to_string());
    }
    if mentions_dolby && codecs.checked && !codecs.dolby_audio() {
        warning.missing_audio_codec = true;
        warning.unsupported_audio_codec = Some("Dolby Digital (AC-3 / E-AC-3)".to_string());
    }
    warning
}

fn inspect_item_codecs(item: &MediaPlaybackItem) {
    let mut unsupported_video: Option<String> = None;
    let mut has_supported_video = false;
    let mut has_any_video = false;
    if let Ok(vtracks) = item.VideoTracks() {
        let count = vtracks.Size().unwrap_or(0);
        has_any_video = count > 0;
        for i in 0..count {
            if let Ok(track) = vtracks.GetAt(i) {
                let status = track
                    .SupportInfo()
                    .and_then(|s| s.DecoderStatus())
                    .unwrap_or(MediaDecoderStatus::FullySupported);
                let subtype = track
                    .GetEncodingProperties()
                    .and_then(|p| p.Subtype())
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();
                let friendly = friendly_codec_name(&subtype);
                if status == MediaDecoderStatus::FullySupported
                    || status == MediaDecoderStatus::Degraded
                {
                    has_supported_video = true;
                } else if unsupported_video.is_none() {
                    unsupported_video = Some(friendly);
                }
            }
        }
    }

    let mut unsupported_audio: Option<String> = None;
    let mut has_supported_audio = false;
    let mut has_any_audio = false;
    if let Ok(atracks) = item.AudioTracks() {
        let count = atracks.Size().unwrap_or(0);
        has_any_audio = count > 0;
        for i in 0..count {
            if let Ok(track) = atracks.GetAt(i) {
                let status = track
                    .SupportInfo()
                    .and_then(|s| s.DecoderStatus())
                    .unwrap_or(MediaDecoderStatus::FullySupported);
                let subtype = track
                    .GetEncodingProperties()
                    .and_then(|p| p.Subtype())
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();
                let friendly = friendly_codec_name(&subtype);
                if status == MediaDecoderStatus::FullySupported
                    || status == MediaDecoderStatus::Degraded
                {
                    has_supported_audio = true;
                } else if unsupported_audio.is_none() {
                    unsupported_audio = Some(friendly);
                }
            }
        }
    }

    if let Ok(mut w) = warning_cache().lock() {
        if has_any_video {
            if has_supported_video {
                w.missing_hevc = false;
                w.unsupported_video_codec = None;
            } else if let Some(vcodec) = unsupported_video {
                let upper = vcodec.to_ascii_uppercase();
                w.missing_hevc = upper.contains("HEVC") || upper.contains("H.265");
                w.unsupported_video_codec = Some(vcodec);
            }
        }
        if has_any_audio {
            if has_supported_audio {
                w.missing_audio_codec = false;
                w.unsupported_audio_codec = None;
            } else if let Some(acodec) = unsupported_audio {
                w.missing_audio_codec = true;
                w.unsupported_audio_codec = Some(acodec);
            }
        }
    }
}

fn friendly_codec_name(raw_subtype: &str) -> String {
    let up = raw_subtype.trim().to_ascii_uppercase();
    if up.contains("HEVC") || up.contains("HVC1") || up.contains("HEV1") {
        "HEVC (H.265)".to_string()
    } else if up.contains("EAC3") || up.contains("DDPLUS") || up.contains("EC-3") {
        "Dolby Digital Plus (E-AC-3)".to_string()
    } else if up.contains("AC3") || up.contains("AC-3") || up.contains("DOLBY") {
        "Dolby Digital (AC-3)".to_string()
    } else if up.contains("DTS") {
        "DTS Surround".to_string()
    } else if up.contains("TRUEHD") || up.contains("MLP") {
        "Dolby TrueHD".to_string()
    } else if up.contains("AV01") || up.contains("AV1") {
        "AV1".to_string()
    } else if up.contains("H264") || up.contains("AVC") {
        "H.264 / AVC".to_string()
    } else if up.contains("AAC") {
        "AAC".to_string()
    } else if up.contains("OPUS") {
        "Opus".to_string()
    } else if up.contains("FLAC") {
        "FLAC".to_string()
    } else if up.contains("MP3") {
        "MP3".to_string()
    } else if up.is_empty() {
        "Unsupported codec".to_string()
    } else {
        raw_subtype.trim().to_string()
    }
}

pub fn attach_and_play(
    panel: &SwapChainPanel,
    url: &str,
    title: &str,
    stream_hint: &str,
    poster_url: Option<&str>,
    resume_seconds: Option<f64>,
) -> Result<()> {
    NATIVE_PLAYER.with(|slot| {
        let mut guard = slot.borrow_mut();
        if let Some(existing) = guard.take() {
            let _ = existing.media_player.Pause();
            let _ = existing.media_player.Close();
        }
        let mut player = Dx12VideoPlayer::create(panel)?;
        player.load_and_play(url, title, stream_hint, poster_url, resume_seconds)?;
        *guard = Some(player);
        Ok(())
    })
}

pub fn toggle_play_pause() -> bool {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(player) = guard.as_ref() else {
            return false;
        };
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
    })
}

pub fn seek_relative(delta_seconds: i64) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(player) = guard.as_ref() else {
            return;
        };
        if let Ok(session) = player.media_player.PlaybackSession() {
            if let Ok(pos) = session.Position() {
                let target = (pos.Duration + delta_seconds * TICKS_PER_SECOND).max(0);
                let _ = session.SetPosition(TimeSpan { Duration: target });
            }
        }
    });
}

pub fn seek_to_seconds(seconds: f64) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(player) = guard.as_ref() else {
            return;
        };
        if let Ok(session) = player.media_player.PlaybackSession() {
            let target = (seconds.max(0.0) * TICKS_PER_SECOND as f64) as i64;
            let _ = session.SetPosition(TimeSpan { Duration: target });
        }
    });
}

pub fn set_volume(volume: f64) {
    NATIVE_PLAYER.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(player) = guard.as_mut() else {
            return;
        };
        let clamped = volume.clamp(0.0, 1.0);
        if clamped > 0.0 && player.muted {
            player.muted = false;
            let _ = player.media_player.SetIsMuted(false);
        }
        let _ = player.media_player.SetVolume(clamped);
    });
}

/// Returns `(position_seconds, duration_seconds, is_playing)` for live Windows 11 player UI updates.
pub fn playback_progress() -> Option<(f64, f64, bool)> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let player = guard.as_ref()?;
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
    })
}

pub fn toggle_mute() -> bool {
    NATIVE_PLAYER.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(player) = guard.as_mut() else {
            return false;
        };
        player.muted = !player.muted;
        let _ = player.media_player.SetIsMuted(player.muted);
        player.muted
    })
}

pub fn update_viewport(width: f64, height: f64, scale_x: f32, scale_y: f32) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(player) = guard.as_ref() else {
            return;
        };
        if width <= 1.0 || height <= 1.0 {
            return;
        }
        let sx = (width as f32 * scale_x.max(1.0)) / crate::dx12::WIDTH as f32;
        let sy = (height as f32 * scale_y.max(1.0)) / crate::dx12::HEIGHT as f32;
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
    });
}

pub fn audio_tracks() -> Vec<MediaTrack> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(item) = guard.as_ref().and_then(|p| p.playback_item.as_ref()) else {
            return Vec::new();
        };
        let Ok(list) = item.AudioTracks() else {
            return Vec::new();
        };
        let count = list.Size().unwrap_or(0);
        let selected_idx = list.SelectedIndex().unwrap_or(-1);
        let mut tracks = Vec::with_capacity(count as usize);

        for i in 0..count {
            let Ok(track) = list.GetAt(i) else {
                continue;
            };
            let lang_raw = track
                .Language()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let label_raw = track
                .Label()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let props = track.GetEncodingProperties().ok();
            let codec = props
                .as_ref()
                .and_then(|p| p.Subtype().ok())
                .map(|s| friendly_codec_name(&s.to_string_lossy()))
                .unwrap_or_default();
            let channels = props
                .as_ref()
                .and_then(|p| p.ChannelCount().ok())
                .unwrap_or(0);
            let unsupported = track
                .SupportInfo()
                .and_then(|s| s.DecoderStatus())
                .map(|st| {
                    st != MediaDecoderStatus::FullySupported && st != MediaDecoderStatus::Degraded
                })
                .unwrap_or(false);

            let lang_name = if lang_raw.trim().is_empty() {
                String::new()
            } else {
                display_language_name(&lang_raw)
            };
            let mut title = match (lang_name.is_empty(), label_raw.trim().is_empty()) {
                (false, false) if !label_raw.eq_ignore_ascii_case(&lang_name) => {
                    format!("{lang_name} — {}", label_raw.trim())
                }
                (false, _) => lang_name,
                (true, false) => label_raw.trim().to_string(),
                (true, true) => format!("Audio Track {}", i + 1),
            };
            let ch_label = match channels {
                6 => "5.1",
                8 => "7.1",
                2 => "Stereo",
                1 => "Mono",
                _ => "",
            };
            let mut tags = Vec::new();
            if !codec.is_empty() {
                tags.push(codec);
            }
            if !ch_label.is_empty() {
                tags.push(ch_label.to_string());
            }
            if unsupported {
                tags.push("Codec Missing".to_string());
            }
            if !tags.is_empty() {
                title.push_str(&format!(" ({})", tags.join(" · ")));
            }

            tracks.push(MediaTrack {
                id: i as i64,
                label: title,
                selected: selected_idx == i as i32,
            });
        }
        tracks
    })
}

pub fn select_audio_track(track_id: i64) {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(item) = guard.as_ref().and_then(|p| p.playback_item.as_ref()) else {
            return;
        };
        if let Ok(list) = item.AudioTracks() {
            let _ = list.SetSelectedIndex(track_id as i32);
        }
    });
}

pub fn subtitle_tracks() -> Vec<MediaTrack> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(item) = guard.as_ref().and_then(|p| p.playback_item.as_ref()) else {
            return Vec::new();
        };
        let Ok(list) = item.TimedMetadataTracks() else {
            return Vec::new();
        };
        let count = list.Size().unwrap_or(0);
        let mut tracks = Vec::new();
        for i in 0..count {
            let Ok(track) = list.GetAt(i) else {
                continue;
            };
            let kind = track
                .TimedMetadataKind()
                .unwrap_or(TimedMetadataKind::Subtitle);
            if kind != TimedMetadataKind::Subtitle && kind != TimedMetadataKind::Caption {
                continue;
            }
            let lang_raw = track
                .Language()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let label_raw = track
                .Label()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let lang_name = if lang_raw.trim().is_empty() {
                String::new()
            } else {
                display_language_name(&lang_raw)
            };
            let title = match (lang_name.is_empty(), label_raw.trim().is_empty()) {
                (false, false) if !label_raw.eq_ignore_ascii_case(&lang_name) => {
                    format!("{lang_name} — {}", label_raw.trim())
                }
                (false, _) => lang_name,
                (true, false) => label_raw.trim().to_string(),
                (true, true) => format!("Embedded Subtitle {}", i + 1),
            };
            let mode = list
                .GetPresentationMode(i)
                .unwrap_or(TimedMetadataTrackPresentationMode::Disabled);
            let selected = mode == TimedMetadataTrackPresentationMode::ApplicationPresented
                || mode == TimedMetadataTrackPresentationMode::PlatformPresented;
            tracks.push(MediaTrack {
                id: i as i64,
                label: title,
                selected,
            });
        }
        tracks
    })
}

pub fn select_subtitle_track(track_id: Option<i64>) {
    clear_external_subtitles();
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let Some(item) = guard.as_ref().and_then(|p| p.playback_item.as_ref()) else {
            return;
        };
        if let Ok(list) = item.TimedMetadataTracks() {
            let count = list.Size().unwrap_or(0);
            for i in 0..count {
                let mode = if track_id == Some(i as i64) {
                    TimedMetadataTrackPresentationMode::ApplicationPresented
                } else {
                    TimedMetadataTrackPresentationMode::Disabled
                };
                let _ = list.SetPresentationMode(i, mode);
            }
        }
    });
}

pub fn active_external_subtitle_url() -> Option<String> {
    external_subs_cache()
        .lock()
        .ok()
        .and_then(|s| s.active_url.clone())
}

pub fn add_external_subtitle(url: &str, title: &str, _lang: &str) {
    // Disable embedded tracks so only the selected online subtitle renders.
    select_subtitle_track(None);
    let url_owned = url.to_string();
    let title_owned = title.to_string();
    if let Ok(mut state) = external_subs_cache().lock() {
        state.active_url = Some(url_owned.clone());
        state.cues.clear();
    }
    if let Some(handle) = RUNTIME_HANDLE.get() {
        handle.spawn(async move {
            match fetch_subtitle_cues(&url_owned).await {
                Ok(cues) => {
                    tracing::info!("Loaded {} subtitle cues for {}", cues.len(), title_owned);
                    if let Ok(mut state) = external_subs_cache().lock() {
                        if state.active_url.as_deref() == Some(url_owned.as_str()) {
                            state.cues = cues;
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!("Failed to load subtitle {title_owned}: {err:#}");
                }
            }
        });
    }
}

pub fn current_subtitle_text(position_seconds: f64) -> Option<String> {
    if let Ok(state) = external_subs_cache().lock() {
        if state.active_url.is_some() {
            return active_cue_text(&state.cues, position_seconds);
        }
    }

    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let item = guard.as_ref()?.playback_item.as_ref()?;
        let list = item.TimedMetadataTracks().ok()?;
        let count = list.Size().ok()?;
        let mut lines_out = Vec::new();
        for i in 0..count {
            let mode = list
                .GetPresentationMode(i)
                .unwrap_or(TimedMetadataTrackPresentationMode::Disabled);
            if mode != TimedMetadataTrackPresentationMode::ApplicationPresented {
                continue;
            }
            if let Ok(track) = list.GetAt(i) {
                if let Ok(active_cues) = track.ActiveCues() {
                    let cue_count = active_cues.Size().unwrap_or(0);
                    for c in 0..cue_count {
                        if let Ok(cue) = active_cues.GetAt(c) {
                            if let Ok(text_cue) = cue.cast::<TimedTextCue>() {
                                if let Ok(lines) = text_cue.Lines() {
                                    let line_count = lines.Size().unwrap_or(0);
                                    for l in 0..line_count {
                                        if let Ok(line) = lines.GetAt(l) {
                                            if let Ok(t) = line.Text() {
                                                let s = t.to_string_lossy();
                                                if !s.trim().is_empty() {
                                                    lines_out.push(s.trim().to_string());
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if lines_out.is_empty() {
            None
        } else {
            Some(lines_out.join("\n"))
        }
    })
}

fn clear_external_subtitles() {
    if let Ok(mut state) = external_subs_cache().lock() {
        state.active_url = None;
        state.cues.clear();
    }
}

pub fn shutdown() {
    clear_external_subtitles();
    if let Ok(mut w) = warning_cache().lock() {
        *w = StreamCodecWarning::default();
    }
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow_mut().take() {
            let _ = player.media_player.Pause();
            let _ = player.media_player.Close();
        }
    });
}
