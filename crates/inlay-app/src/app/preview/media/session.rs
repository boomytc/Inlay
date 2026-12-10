//! 后台音视频播放会话管理，封装原生解码与 `FFmpeg` 回退转码线程。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use inlay_editor::shell::Shell;
use inlay_i18n::t;
use inlay_preview::image::Pixels;
use inlay_preview::media::{MediaInfo, MediaKind, PlaybackSnapshot, Player};
use tempfile::TempPath;

use super::ffmpeg;
use crate::app::UserEvent;

/// 后台播放线程轮询帧与进度的间隔。
const POLL_INTERVAL: Duration = Duration::from_millis(30);
/// Seek 之后保持短时高频拉帧的窗口时长，保证暂停状态下拖进度条也能立即显示新帧。
const SEEK_WINDOW: Duration = Duration::from_millis(1200);

pub(crate) enum MediaCommand {
    Play,
    Pause,
    Seek(f64),
    SetVolume(f32),
    SetMuted(bool),
    SetRate(f32),
    SetLooping(bool),
    SetTargetSize(u32, u32),
    Stop,
}

pub(crate) enum SessionEvent {
    Transcoding(u64),
    Opened(u64, Result<(MediaInfo, Option<Pixels>), (String, bool)>),
    Update(u64, PlaybackSnapshot, Option<Pixels>),
}

/// 启动后台媒体会话所需参数。
pub(crate) struct MediaStart {
    pub(crate) path: PathBuf,
    pub(crate) temp: Option<TempPath>,
    pub(crate) guard: Option<Arc<dyn std::any::Any + Send + Sync>>,
    pub(crate) kind: MediaKind,
    pub(crate) shell: Shell,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    pub(crate) looping: bool,
    pub(crate) autoplay: bool,
    pub(crate) proxy: Option<crate::inlay::WindowProxy>,
}

/// 单个媒体播放会话，管理后台 `inlay-media` 线程与当前解码帧。
pub(crate) struct MediaSession {
    pub(crate) generation: u64,
    commands: Option<mpsc::Sender<MediaCommand>>,
    events_tx: mpsc::Sender<SessionEvent>,
    pub(crate) events_rx: mpsc::Receiver<SessionEvent>,
    pub(crate) info: Option<MediaInfo>,
    pub(crate) snapshot: PlaybackSnapshot,
    pub(crate) frame: Option<Arc<Pixels>>,
    pub(crate) target_size: (u32, u32),
    pub(crate) rate: f32,
    pub(crate) looping: bool,
    pub(crate) seeking: Option<f64>,
    pub(crate) transcode_cancel: Arc<AtomicBool>,
}

impl Default for MediaSession {
    fn default() -> Self {
        Self::with_looping(false)
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        self.reset();
    }
}

impl MediaSession {
    /// 创建带初始循环标志的空闲播放会话。
    pub(crate) fn with_looping(looping: bool) -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        Self {
            generation: 0,
            commands: None,
            events_tx,
            events_rx,
            info: None,
            snapshot: PlaybackSnapshot::default(),
            frame: None,
            target_size: (960, 540),
            rate: 1.0,
            looping,
            seeking: None,
            transcode_cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 停止并释放当前播放会话与关联的临时文件。
    pub(crate) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.transcode_cancel.store(true, Ordering::Relaxed);
        if let Some(tx) = self.commands.take() {
            let _ = tx.send(MediaCommand::Stop);
        }
        while self.events_rx.try_recv().is_ok() {}
        self.info = None;
        self.snapshot = PlaybackSnapshot::default();
        self.frame = None;
        self.rate = 1.0;
        self.looping = false;
        self.seeking = None;
    }

    /// 启动后台媒体解码与播放线程，原生不支持时自动尝试 `FFmpeg` 转码回退。
    pub(crate) fn start(&mut self, cfg: MediaStart) {
        self.reset();
        let MediaStart {
            path,
            temp,
            guard,
            kind,
            shell,
            volume,
            muted,
            looping,
            autoplay,
            proxy,
        } = cfg;
        self.looping = looping;
        let transcode_cancel = Arc::new(AtomicBool::new(false));
        self.transcode_cancel = Arc::clone(&transcode_cancel);
        let generation = self.generation;
        let (cmd_tx, cmd_rx) = mpsc::channel::<MediaCommand>();
        self.commands = Some(cmd_tx);
        let events_tx = self.events_tx.clone();
        let initial_size = self.target_size;
        let rate = self.rate;

        let notify = move || {
            if let Some(proxy) = &proxy {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        };

        let spawned = std::thread::Builder::new()
            .name("inlay-media".to_owned())
            .spawn(move || {
                // 先声明源临时文件、生命周期守卫与转码临时文件，使函数返回或提前退出时先释放
                // `player` 持有的文件句柄（Windows 必需），再删除临时文件。
                let _temp = temp;
                let _guard = guard;
                let mut _transcoded: Option<TempPath> = None;
                let opened = match Player::open(&path, volume, muted, rate, looping) {
                    Ok(res) => Ok(res),
                    Err(native_err) => match ffmpeg::find(&shell) {
                        Some(bin) => {
                            if events_tx
                                .send(SessionEvent::Transcoding(generation))
                                .is_err()
                            {
                                return;
                            }
                            notify();
                            match ffmpeg::transcode(&bin, &path, kind, &transcode_cancel) {
                                Ok(out_temp) => {
                                    let out_path = out_temp.to_path_buf();
                                    _transcoded = Some(out_temp);
                                    Player::open(&out_path, volume, muted, rate, looping)
                                        .map_err(|e| (e, false))
                                }
                                Err(err) => {
                                    if transcode_cancel.load(Ordering::Relaxed) {
                                        return;
                                    }
                                    Err((err, false))
                                }
                            }
                        }
                        None => Err((native_err, ffmpeg::download_url().is_some())),
                    },
                };
                let (mut player, info, first) = match opened {
                    Ok(res) => res,
                    Err(err) => {
                        let _ = events_tx.send(SessionEvent::Opened(generation, Err(err)));
                        notify();
                        return;
                    }
                };
                if autoplay {
                    player.play();
                }
                if events_tx
                    .send(SessionEvent::Opened(generation, Ok((info, first))))
                    .is_err()
                {
                    return;
                }
                notify();

                let mut target_w = initial_size.0.max(1);
                let mut target_h = initial_size.1.max(1);
                let mut active = autoplay;
                let mut seek_until: Option<Instant> = None;
                let mut last_report = Instant::now();
                let mut last_playing = autoplay;
                let mut last_position_secs = 0.0f64;

                loop {
                    let keep_polling =
                        active || seek_until.is_some_and(|until| Instant::now() < until);
                    let first_cmd = if keep_polling {
                        match cmd_rx.recv_timeout(POLL_INTERVAL) {
                            Ok(cmd) => Some(cmd),
                            Err(mpsc::RecvTimeoutError::Timeout) => None,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    } else {
                        match cmd_rx.recv() {
                            Ok(cmd) => Some(cmd),
                            Err(_) => return,
                        }
                    };

                    let mut need_emit = false;
                    for cmd in first_cmd.into_iter().chain(cmd_rx.try_iter()) {
                        match cmd {
                            MediaCommand::Play => {
                                player.play();
                                need_emit = true;
                            }
                            MediaCommand::Pause => {
                                player.pause();
                                need_emit = true;
                            }
                            MediaCommand::Seek(secs) => {
                                player.seek(secs);
                                seek_until = Some(Instant::now() + SEEK_WINDOW);
                                need_emit = true;
                            }
                            MediaCommand::SetVolume(v) => player.set_volume(v),
                            MediaCommand::SetMuted(m) => player.set_muted(m),
                            MediaCommand::SetRate(r) => player.set_rate(r),
                            MediaCommand::SetLooping(l) => player.set_looping(l),
                            MediaCommand::SetTargetSize(w, h) => {
                                target_w = w.max(1);
                                target_h = h.max(1);
                            }
                            MediaCommand::Stop => return,
                        }
                    }

                    let (snap, frame) = player.poll(target_w, target_h);
                    active = snap.playing;
                    if !active && frame.is_some() {
                        seek_until = None;
                    }
                    if frame.is_some()
                        || snap.playing != last_playing
                        || need_emit
                        || (!snap.playing
                            && (snap.position_secs - last_position_secs).abs() >= 0.05)
                        || (snap.playing && last_report.elapsed() >= Duration::from_millis(80))
                    {
                        last_playing = snap.playing;
                        last_position_secs = snap.position_secs;
                        last_report = Instant::now();
                        if events_tx
                            .send(SessionEvent::Update(generation, snap, frame))
                            .is_err()
                        {
                            return;
                        }
                        notify();
                    }
                }
            });

        if spawned.is_err() {
            self.commands = None;
            let _ = self.events_tx.send(SessionEvent::Opened(
                generation,
                Err((t!("preview-media-unsupported").to_owned(), false)),
            ));
        }
    }

    pub(crate) fn send(&self, cmd: MediaCommand) {
        if let Some(tx) = &self.commands {
            let _ = tx.send(cmd);
        }
    }

    pub(crate) fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
        self.send(MediaCommand::SetLooping(looping));
    }

    pub(crate) fn set_target_size(&mut self, w: u32, h: u32) {
        let size = (w.max(1), h.max(1));
        if self.target_size != size {
            self.target_size = size;
            self.send(MediaCommand::SetTargetSize(size.0, size.1));
        }
    }

    pub(crate) fn display_position(&self) -> f64 {
        self.seeking.unwrap_or(self.snapshot.position_secs)
    }
}
