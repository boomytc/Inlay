//! Windows 上用 `Windows.Media.Playback.MediaPlayer`（Frame Server 模式）和 Direct3D11
//! 离屏表面播放本地音视频并拉取 RGBA 视频帧。

#![allow(unsafe_code)] // Direct3D11 / DXGI 离屏纹理映射与 WinRT 互操作

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::DirectX::Direct3D11::{IDirect3DDevice, IDirect3DSurface};
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlayer, MediaPlayerFailedEventArgs};
use windows::Storage::StorageFile;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, CreateDirect3D11SurfaceFromDXGISurface,
};
use windows::core::{HSTRING, IInspectable, Interface};

use super::{MediaInfo, MediaKind, Pixels, PlaybackSnapshot, bgra_to_rgba_scaled, fit_size};

/// WinRT `TimeSpan` 的刻度（100 纳秒/刻度，每秒 10^7 刻度）。
const TICKS_PER_SEC: f64 = 10_000_000.0;
const OPEN_TIMEOUT: Duration = Duration::from_secs(8);

pub(super) fn supported() -> bool {
    true
}

#[derive(Default)]
struct SharedEvents {
    opened: bool,
    failed: Option<String>,
    ended: bool,
    frame_available: bool,
}

struct FrameSurface {
    width: u32,
    height: u32,
    gpu_tex: ID3D11Texture2D,
    staging_tex: ID3D11Texture2D,
    winrt_surface: IDirect3DSurface,
}

pub(super) struct Player {
    player: MediaPlayer,
    source: MediaSource,
    events: Arc<(Mutex<SharedEvents>, Condvar)>,
    info: MediaInfo,
    d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    _winrt_device: IDirect3DDevice,
    surface: Option<FrameSurface>,
    playing: bool,
    ended: bool,
    rate: f32,
    looping: bool,
    seek_hold: Option<(f64, Instant)>,
}

pub(super) fn first_frame(
    path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(MediaInfo, Option<Pixels>), String> {
    let (mut player, info, _) = Player::open(path, 0.0, true, 1.0, false)?;
    let frame = if info.has_video {
        let (w, h) = fit_size(info.width, info.height, max_width, max_height);
        let deadline = Instant::now() + Duration::from_millis(800);
        loop {
            let (_, px) = player.poll(w, h);
            if px.is_some() || Instant::now() >= deadline {
                break px;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    } else {
        None
    };
    Ok((info, frame))
}

impl Player {
    pub(super) fn open(
        path: &Path,
        volume: f32,
        muted: bool,
        rate: f32,
        looping: bool,
    ) -> Result<(Player, MediaInfo, Option<Pixels>), String> {
        let (d3d_device, d3d_context, winrt_device) = create_d3d_device()?;

        let abs_path = std::path::absolute(path);
        let winrt_path = abs_path.as_deref().unwrap_or(path);
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(winrt_path))
            .and_then(|op| op.join())
            .map_err(|e| open_failed(&e.message()))?;
        let source =
            MediaSource::CreateFromStorageFile(&file).map_err(|e| open_failed(&e.message()))?;

        let player = MediaPlayer::new().map_err(|e| open_failed(&e.message()))?;
        player
            .SetAutoPlay(false)
            .map_err(|e| open_failed(&e.message()))?;
        player
            .SetIsVideoFrameServerEnabled(true)
            .map_err(|e| open_failed(&e.message()))?;
        player
            .SetVolume(f64::from(volume))
            .map_err(|e| open_failed(&e.message()))?;
        player
            .SetIsMuted(muted)
            .map_err(|e| open_failed(&e.message()))?;
        player
            .SetIsLoopingEnabled(looping)
            .map_err(|e| open_failed(&e.message()))?;

        let events = Arc::new((Mutex::new(SharedEvents::default()), Condvar::new()));

        {
            let ev = Arc::clone(&events);
            player
                .MediaOpened(&TypedEventHandler::<MediaPlayer, IInspectable>::new(
                    move |_, _| {
                        let mut guard = ev.0.lock().unwrap_or_else(|e| e.into_inner());
                        guard.opened = true;
                        ev.1.notify_all();
                        Ok(())
                    },
                ))
                .map_err(|e| open_failed(&e.message()))?;
        }
        {
            let ev = Arc::clone(&events);
            player
                .MediaFailed(
                    &TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(
                        move |_, args| {
                            let msg = args
                                .as_ref()
                                .and_then(|a| a.ErrorMessage().ok())
                                .map(|s| s.to_string())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| {
                                    inlay_i18n::t!("preview-media-unsupported").to_owned()
                                });
                            let mut guard = ev.0.lock().unwrap_or_else(|e| e.into_inner());
                            guard.failed = Some(msg);
                            ev.1.notify_all();
                            Ok(())
                        },
                    ),
                )
                .map_err(|e| open_failed(&e.message()))?;
        }
        {
            let ev = Arc::clone(&events);
            player
                .MediaEnded(&TypedEventHandler::<MediaPlayer, IInspectable>::new(
                    move |_, _| {
                        let mut guard = ev.0.lock().unwrap_or_else(|e| e.into_inner());
                        guard.ended = true;
                        Ok(())
                    },
                ))
                .map_err(|e| open_failed(&e.message()))?;
        }
        {
            let ev = Arc::clone(&events);
            player
                .VideoFrameAvailable(&TypedEventHandler::<MediaPlayer, IInspectable>::new(
                    move |_, _| {
                        let mut guard = ev.0.lock().unwrap_or_else(|e| e.into_inner());
                        guard.frame_available = true;
                        Ok(())
                    },
                ))
                .map_err(|e| open_failed(&e.message()))?;
        }

        player
            .SetSource(&source)
            .map_err(|e| open_failed(&e.message()))?;

        // 等待 MediaOpened 或 MediaFailed。
        {
            let deadline = Instant::now() + OPEN_TIMEOUT;
            let mut guard = events.0.lock().unwrap_or_else(|e| e.into_inner());
            while !guard.opened && guard.failed.is_none() {
                let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                    drop(guard);
                    let _ = player.Close();
                    let _ = source.Close();
                    return Err(open_failed("timed out"));
                };
                let (g, _) = events
                    .1
                    .wait_timeout(guard, rem)
                    .unwrap_or_else(|e| e.into_inner());
                guard = g;
            }
            if let Some(err) = guard.failed.take() {
                drop(guard);
                let _ = player.Close();
                let _ = source.Close();
                return Err(open_failed(&err));
            }
        }

        let session = player
            .PlaybackSession()
            .map_err(|e| open_failed(&e.message()))?;
        let width = session.NaturalVideoWidth().unwrap_or(0);
        let height = session.NaturalVideoHeight().unwrap_or(0);
        let duration_ticks = session.NaturalDuration().map(|t| t.Duration).unwrap_or(0);
        let duration_secs = (duration_ticks as f64 / TICKS_PER_SEC).max(0.0);
        let has_video = width > 0 && height > 0;
        let kind = if has_video {
            MediaKind::Video
        } else {
            super::kind_of(path).unwrap_or(MediaKind::Audio)
        };
        let has_audio = !has_video || super::kind_of(path) == Some(MediaKind::Video);
        let info = MediaInfo {
            kind,
            duration_secs,
            width,
            height,
            has_video,
            has_audio,
        };

        let _ = session.SetPlaybackRate(f64::from(rate));

        let mut instance = Player {
            player,
            source,
            events,
            info,
            d3d_device,
            d3d_context,
            _winrt_device: winrt_device,
            surface: None,
            playing: false,
            ended: false,
            rate,
            looping,
            seek_hold: None,
        };

        let first = if has_video {
            let (w, h) = fit_size(width, height, super::MAX_FRAME_SIDE, super::MAX_FRAME_SIDE);
            let deadline = Instant::now() + Duration::from_millis(400);
            loop {
                if let Some(px) = instance.try_copy_frame(w, h) {
                    break Some(px);
                }
                if Instant::now() >= deadline {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        } else {
            None
        };

        Ok((instance, info, first))
    }

    pub(super) fn play(&mut self) {
        let raw_pos = self
            .player
            .PlaybackSession()
            .and_then(|s| s.Position())
            .map(|t| (t.Duration as f64 / TICKS_PER_SEC).max(0.0))
            .unwrap_or(0.0);
        let pos = self
            .seek_hold
            .filter(|&(_, until)| Instant::now() < until)
            .map_or(raw_pos, |(target, _)| target);
        if self.ended
            || (self.info.duration_secs > 0.0 && pos >= (self.info.duration_secs - 0.05).max(0.0))
        {
            self.seek(0.0);
        }
        self.playing = true;
        self.ended = false;
        if let Ok(session) = self.player.PlaybackSession() {
            let _ = session.SetPlaybackRate(f64::from(self.rate));
        }
        let _ = self.player.Play();
    }

    pub(super) fn pause(&mut self) {
        self.playing = false;
        let _ = self.player.Pause();
    }

    pub(super) fn seek(&mut self, secs: f64) {
        let clamped = if self.info.duration_secs > 0.0 {
            secs.clamp(0.0, self.info.duration_secs)
        } else {
            secs.max(0.0)
        };
        self.ended = false;
        self.seek_hold = Some((clamped, Instant::now() + Duration::from_millis(600)));
        if let Ok(session) = self.player.PlaybackSession() {
            let _ = session.SetPosition(TimeSpan {
                Duration: (clamped * TICKS_PER_SEC).round() as i64,
            });
        }
    }

    pub(super) fn set_volume(&mut self, volume: f32) {
        let _ = self.player.SetVolume(f64::from(volume));
    }

    pub(super) fn set_muted(&mut self, muted: bool) {
        let _ = self.player.SetIsMuted(muted);
    }

    pub(super) fn set_rate(&mut self, rate: f32) {
        self.rate = rate;
        if let Ok(session) = self.player.PlaybackSession() {
            let _ = session.SetPlaybackRate(f64::from(rate));
        }
    }

    pub(super) fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
        let _ = self.player.SetIsLoopingEnabled(looping);
    }

    pub(super) fn poll(
        &mut self,
        max_width: u32,
        max_height: u32,
    ) -> (PlaybackSnapshot, Option<Pixels>) {
        let (ended_ev, frame_ready) = {
            let mut guard = self.events.0.lock().unwrap_or_else(|e| e.into_inner());
            let ended = std::mem::take(&mut guard.ended);
            let frame = std::mem::take(&mut guard.frame_available);
            (ended, frame)
        };
        if ended_ev && !self.looping {
            self.playing = false;
            self.ended = true;
        }
        let raw_pos = self
            .player
            .PlaybackSession()
            .and_then(|s| s.Position())
            .map(|t| (t.Duration as f64 / TICKS_PER_SEC).max(0.0))
            .unwrap_or(0.0);
        let pos = if let Some((target, until)) = self.seek_hold {
            if (raw_pos - target).abs() <= 0.25 || Instant::now() >= until {
                self.seek_hold = None;
                raw_pos
            } else {
                target
            }
        } else {
            raw_pos
        };

        let frame = if self.info.has_video && frame_ready {
            let (w, h) = fit_size(self.info.width, self.info.height, max_width, max_height);
            self.try_copy_frame(w, h)
        } else {
            None
        };

        (
            PlaybackSnapshot {
                playing: self.playing,
                ended: self.ended,
                position_secs: pos,
                duration_secs: self.info.duration_secs,
            },
            frame,
        )
    }

    fn try_copy_frame(&mut self, width: u32, height: u32) -> Option<Pixels> {
        let needs_rebuild = self
            .surface
            .as_ref()
            .is_none_or(|s| s.width != width || s.height != height);
        if needs_rebuild {
            self.surface = create_frame_surface(&self.d3d_device, width, height).ok();
        }
        let surface = self.surface.as_ref()?;
        self.player
            .CopyFrameToVideoSurface(&surface.winrt_surface)
            .ok()?;

        // SAFETY: `gpu_tex` 与 `staging_tex` 均为同一 `d3d_device` 创建的相同尺寸、格式纹理，
        // 仅在打开本 `Player` 的后台线程访问。
        unsafe {
            self.d3d_context
                .CopyResource(&surface.staging_tex, &surface.gpu_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.d3d_context
                .Map(
                    &surface.staging_tex,
                    0,
                    D3D11_MAP_READ,
                    0,
                    Some(&mut mapped),
                )
                .ok()?;
            let stride = mapped.RowPitch as usize;
            let out = if !mapped.pData.is_null() && stride >= width as usize * 4 {
                let total = (height as usize - 1) * stride + width as usize * 4;
                let slice = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), total);
                Some(bgra_to_rgba_scaled(
                    slice, width, height, stride, width, height, 0,
                ))
            } else {
                None
            };
            self.d3d_context.Unmap(&surface.staging_tex, 0);
            out
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.player.Pause();
        let _ = self.player.Close();
        let _ = self.source.Close();
    }
}

fn open_failed(detail: &str) -> String {
    inlay_i18n::t!("preview-media-open-failed", error = detail).to_owned()
}

fn create_d3d_device() -> Result<(ID3D11Device, ID3D11DeviceContext, IDirect3DDevice), String> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    // SAFETY: 标准 `D3D11CreateDevice` 离屏初始化，优先硬件设备，不可用时回退 WARP 软件设备。
    let hr = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    };
    if hr.is_err() {
        // SAFETY: 同上，回退至 WARP 软件光栅器以兼容无 GPU 的环境。
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| open_failed(&e.message()))?;
    }
    let device = device.ok_or_else(|| open_failed("no D3D11 device"))?;
    let context = context.ok_or_else(|| open_failed("no D3D11 context"))?;
    let dxgi: IDXGIDevice = device.cast().map_err(|e| open_failed(&e.message()))?;
    // SAFETY: 从有效 `IDXGIDevice` 包装 WinRT `IDirect3DDevice`。
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .map_err(|e| open_failed(&e.message()))?;
    let winrt_device: IDirect3DDevice =
        inspectable.cast().map_err(|e| open_failed(&e.message()))?;
    Ok((device, context, winrt_device))
}

fn create_frame_surface(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<FrameSurface, String> {
    let gpu_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..gpu_desc
    };

    let mut gpu_tex: Option<ID3D11Texture2D> = None;
    let mut staging_tex: Option<ID3D11Texture2D> = None;
    // SAFETY: 使用有效 `ID3D11Device` 和合法描述符创建纹理。
    unsafe {
        device
            .CreateTexture2D(&gpu_desc, None, Some(&mut gpu_tex))
            .map_err(|e| open_failed(&e.message()))?;
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging_tex))
            .map_err(|e| open_failed(&e.message()))?;
    }
    let gpu_tex = gpu_tex.ok_or_else(|| open_failed("CreateTexture2D gpu failed"))?;
    let staging_tex = staging_tex.ok_or_else(|| open_failed("CreateTexture2D staging failed"))?;
    let dxgi_surface: IDXGISurface = gpu_tex.cast().map_err(|e| open_failed(&e.message()))?;
    // SAFETY: 从有效 `IDXGISurface` 包装 WinRT `IDirect3DSurface`。
    let inspectable = unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi_surface) }
        .map_err(|e| open_failed(&e.message()))?;
    let winrt_surface: IDirect3DSurface =
        inspectable.cast().map_err(|e| open_failed(&e.message()))?;

    Ok(FrameSurface {
        width,
        height,
        gpu_tex,
        staging_tex,
        winrt_surface,
    })
}
