//! 音视频预览与播放状态：独立标签页播放器和 Markdown 内嵌单活播放器共用底层播放会话。
//!
//! 每个活跃播放会话在专用后台线程 `inlay-media` 中持有 [`inlay_preview::media::Player`]，
//! 暂停时阻塞休眠（零 CPU 占用），播放时或刚 Seek 后的短窗口内定期拉取进度与视频帧并唤醒
//! 主线程重绘。远端主机上的文件默认不自动下载，用户点击「下载并预览」后按 1 MiB 分块拉取
//! 到带原扩展名的本地临时文件后再打开播放，切换或关闭时自动删除临时文件。

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use cpui_render::Rect;
use inlay_editor::{DocumentId, Unsupported, size_text};
use inlay_i18n::t;
use inlay_preview::image::Pixels;
use inlay_preview::media::{MediaInfo, PlaybackSnapshot, Player};
use tempfile::NamedTempFile;
use winit::keyboard::{Key, NamedKey};

use crate::app::{App, UserEvent};

/// 可选的播放倍速档位。
pub(crate) const SPEEDS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
/// 远端文件分块读取大小（1 MiB）。
const DOWNLOAD_CHUNK: u32 = 1 << 20;
/// 后台播放线程轮询帧与进度的间隔。
const POLL_INTERVAL: Duration = Duration::from_millis(30);
/// Seek 之后保持短时高频拉帧的窗口时长，保证暂停状态下拖进度条也能立即显示新帧。
const SEEK_WINDOW: Duration = Duration::from_millis(1200);
/// Markdown 内嵌音视频首帧缓存上限。
const MAX_THUMBS: usize = 64;
/// 方向键快进/快退步长（秒）。
const SEEK_STEP_SECS: f64 = 5.0;
/// 方向键音量调节步长。
const VOLUME_STEP: f32 = 0.05;

/// 媒体控制栏上的可交互控件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaControl {
    /// 播放 / 暂停（控制栏按钮）。
    TogglePlay,
    /// 点击视频画面切换播放 / 暂停（不弹底栏提示）。
    StageToggle,
    /// 进度条轨道。
    SeekTrack,
    /// 静音 / 取消静音。
    Mute,
    /// 音量条轨道。
    VolumeTrack,
    /// 切换播放倍速。
    Speed,
    /// 切换循环播放。
    Loop,
    /// 下载远端文件并播放。
    Download,
    /// 取消远端文件下载。
    CancelDownload,
}

/// 媒体控件命中标识，区分独立标签页播放器与 Markdown 内嵌播放器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MediaControlHit {
    /// 是否属于 Markdown 内嵌播放器。
    pub(crate) embedded: bool,
    /// 具体控件。
    pub(crate) control: MediaControl,
}

/// Markdown 预览中未激活内嵌媒体卡片的点击目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkdownMediaHit {
    /// 所属文档。
    pub(crate) doc: DocumentId,
    /// 媒体块在原文中的偏移标识。
    pub(crate) source: u32,
    /// 解析后的本地或远端工作区路径。
    pub(crate) path: PathBuf,
    /// 是否默认循环。
    pub(crate) looping: bool,
    /// 是否默认静音。
    pub(crate) muted: bool,
}

/// 独立标签页当前的加载/播放阶段。
#[derive(Debug, Clone)]
pub(crate) enum MediaPhase {
    /// 未打开媒体标签页。
    Idle,
    /// 远端文件等待用户确认下载。
    RemotePrompt { size: u64 },
    /// 正在从远端下载到本地临时文件。
    Downloading {
        downloaded: u64,
        total: u64,
        cancel: Arc<AtomicBool>,
    },
    /// 正在后台打开媒体。
    Loading,
    /// 媒体已就绪，可播放与控制。
    Ready,
    /// 打开或下载失败。
    Failed(String),
}

/// Markdown 内嵌音视频的首帧与元数据缓存项。
#[derive(Debug, Clone)]
pub(crate) enum MediaThumbSlot {
    /// 正在后台读取元数据与首帧。
    Loading,
    /// 已读出元数据与可选首帧。
    Ready {
        info: MediaInfo,
        frame: Option<Arc<Pixels>>,
    },
    /// 读取失败。
    Failed,
}

enum MediaCommand {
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

enum SessionEvent {
    Opened(u64, Result<(MediaInfo, Option<Pixels>), String>),
    Update(u64, PlaybackSnapshot, Option<Pixels>),
}

enum DownloadEvent {
    Progress(u64, u64, u64),
    Done(u64, Result<NamedTempFile, String>),
}

enum ThumbEvent {
    Done(PathBuf, Result<(MediaInfo, Option<Pixels>), String>),
}

/// 启动后台媒体会话所需参数。
struct MediaStart {
    path: PathBuf,
    temp: Option<NamedTempFile>,
    volume: f32,
    muted: bool,
    looping: bool,
    autoplay: bool,
    proxy: Option<crate::inlay::WindowProxy>,
}

/// 单个媒体播放会话，管理后台 `inlay-media` 线程与当前解码帧。
pub(crate) struct MediaSession {
    pub(crate) generation: u64,
    commands: Option<mpsc::Sender<MediaCommand>>,
    events_tx: mpsc::Sender<SessionEvent>,
    events_rx: mpsc::Receiver<SessionEvent>,
    pub(crate) info: Option<MediaInfo>,
    pub(crate) snapshot: PlaybackSnapshot,
    pub(crate) frame: Option<Arc<Pixels>>,
    pub(crate) target_size: (u32, u32),
    pub(crate) rate: f32,
    pub(crate) looping: bool,
    pub(crate) seeking: Option<f64>,
    _temp: Option<NamedTempFile>,
}

impl Default for MediaSession {
    fn default() -> Self {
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
            looping: false,
            seeking: None,
            _temp: None,
        }
    }
}

impl MediaSession {
    /// 停止并释放当前播放会话与关联的临时文件。
    pub(crate) fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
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
        self._temp = None;
    }

    /// 启动参数打包结构体，避免 `MediaSession::start` 参数过多。
    fn start(&mut self, cfg: MediaStart) {
        self.reset();
        let MediaStart {
            path,
            temp,
            volume,
            muted,
            looping,
            autoplay,
            proxy,
        } = cfg;
        self.looping = looping;
        self._temp = temp;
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
                let (mut player, info, first) =
                    match Player::open(&path, volume, muted, rate, looping) {
                        Ok(res) => res,
                        Err(reason) => {
                            let _ = events_tx.send(SessionEvent::Opened(generation, Err(reason)));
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
                Err(t!("preview-media-unsupported").to_owned()),
            ));
        }
    }

    fn send(&self, cmd: MediaCommand) {
        if let Some(tx) = &self.commands {
            let _ = tx.send(cmd);
        }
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

/// Markdown 内嵌当前唯一激活的媒体播放项。
pub(crate) struct EmbeddedMedia {
    pub(crate) doc: DocumentId,
    pub(crate) source: u32,
    pub(crate) path: PathBuf,
    pub(crate) session: MediaSession,
    pub(crate) visible: bool,
    pub(crate) loading: bool,
    pub(crate) downloading: Option<(u64, u64, Arc<AtomicBool>)>,
    pub(crate) failed: Option<String>,
    pub(crate) muted: bool,
}

/// 音视频预览与应用内单活调度状态。
pub(crate) struct MediaPreview {
    /// 独立标签页中媒体预览的绘制区域（窗口坐标）。
    pub(crate) area: Rect,
    /// 当前独立标签页对应的文档与版本号。
    pub(crate) doc: Option<(DocumentId, u64)>,
    /// 当前独立标签页的文件路径。
    pub(crate) path: Option<PathBuf>,
    /// 独立标签页加载阶段。
    pub(crate) phase: MediaPhase,
    /// 独立标签页的播放会话。
    pub(crate) session: MediaSession,
    download_tx: mpsc::Sender<DownloadEvent>,
    download_rx: mpsc::Receiver<DownloadEvent>,
    download_gen: u64,
    /// Markdown 内嵌音视频首帧与元数据缓存。
    pub(crate) thumbs: HashMap<PathBuf, MediaThumbSlot>,
    thumb_tx: mpsc::Sender<ThumbEvent>,
    thumb_rx: mpsc::Receiver<ThumbEvent>,
    /// Markdown 内嵌全局单活播放器。
    pub(crate) embedded: Option<EmbeddedMedia>,
    embedded_dl_tx: mpsc::Sender<DownloadEvent>,
    embedded_dl_rx: mpsc::Receiver<DownloadEvent>,
    embedded_dl_gen: u64,
}

impl Default for MediaPreview {
    fn default() -> Self {
        let (download_tx, download_rx) = mpsc::channel();
        let (thumb_tx, thumb_rx) = mpsc::channel();
        let (embedded_dl_tx, embedded_dl_rx) = mpsc::channel();
        Self {
            area: Rect::default(),
            doc: None,
            path: None,
            phase: MediaPhase::Idle,
            session: MediaSession::default(),
            download_tx,
            download_rx,
            download_gen: 0,
            thumbs: HashMap::new(),
            thumb_tx,
            thumb_rx,
            embedded: None,
            embedded_dl_tx,
            embedded_dl_rx,
            embedded_dl_gen: 0,
        }
    }
}

impl Drop for MediaPreview {
    fn drop(&mut self) {
        self.reset();
        self.stop_embedded();
    }
}

impl MediaPreview {
    /// 停止独立标签页的播放和远端下载。
    pub(crate) fn reset(&mut self) {
        if let MediaPhase::Downloading { cancel, .. } = &self.phase {
            cancel.store(true, Ordering::Relaxed);
        }
        self.download_gen = self.download_gen.wrapping_add(1);
        while self.download_rx.try_recv().is_ok() {}
        self.doc = None;
        self.path = None;
        self.phase = MediaPhase::Idle;
        self.session.reset();
    }

    /// 停止 Markdown 内嵌单活播放器。
    pub(crate) fn stop_embedded(&mut self) {
        if let Some(emb) = self.embedded.take()
            && let Some((_, _, cancel)) = emb.downloading
        {
            cancel.store(true, Ordering::Relaxed);
        }
        self.embedded_dl_gen = self.embedded_dl_gen.wrapping_add(1);
        while self.embedded_dl_rx.try_recv().is_ok() {}
    }
}

impl App {
    /// 全局有效音量（0.0 到 1.0）。
    pub(crate) fn media_volume(&self) -> f32 {
        self.state.media_volume.unwrap_or(1.0).clamp(0.0, 1.0)
    }

    /// 全局是否静音。
    pub(crate) fn media_muted(&self) -> bool {
        self.state.media_muted
    }

    /// 检查当前活跃标签页是否为音视频文件；切换离开或文件变化时更新或释放播放会话。
    pub(crate) fn advance_media(&mut self) {
        if self.is_background_pane() {
            return;
        }
        // 若正在播 Markdown 内嵌媒体，但已切离对应文档或切回纯源码视图，立即释放。
        if let Some(emb) = &self.preview.media.embedded {
            let keep = self.editor.active().is_some_and(|d| {
                d.id == emb.doc
                    && (d
                        .unsupported
                        .as_ref()
                        .is_some_and(Unsupported::reads_as_markdown)
                        || d.reading.is_some()
                        || (d.preview_kind() == Some(inlay_editor::PreviewKind::Markdown)
                            && d.preview_mode() != inlay_editor::PreviewMode::Source))
            });
            if !keep {
                self.preview.media.stop_embedded();
            }
        }

        let active = self.editor.active().and_then(|d| match d.unsupported {
            Some(Unsupported::Media(size)) => Some((d.id, d.revision, d.path.clone(), size)),
            _ => None,
        });
        let Some((id, revision, Some(path), size)) = active else {
            if self.preview.media.doc.is_some() {
                self.preview.media.reset();
            }
            return;
        };
        if self.preview.media.doc == Some((id, revision)) {
            return;
        }
        // 打开独立音视频标签或文件重载时停止 Markdown 内嵌播放并清除旧缩略图。
        self.preview.media.stop_embedded();
        self.preview.media.reset();
        self.preview.media.thumbs.remove(&path);
        self.preview.media.doc = Some((id, revision));
        self.preview.media.path = Some(path.clone());

        if inlay_backend::is_remote(&path) {
            self.preview.media.phase = MediaPhase::RemotePrompt { size };
            return;
        }

        let (volume, muted) = (self.media_volume(), self.media_muted());
        let proxy = self.link.proxy.clone();
        self.preview.media.phase = MediaPhase::Loading;
        self.preview.media.session.start(MediaStart {
            path,
            temp: None,
            volume,
            muted,
            looping: false,
            autoplay: false,
            proxy,
        });
    }

    /// 轮询独立播放器、远端下载和 Markdown 内嵌播放器/首帧的后台消息。
    pub(crate) fn poll_media(&mut self) {
        let mut changed = false;

        // 1. 独立标签页下载进度与完成事件
        while let Ok(ev) = self.preview.media.download_rx.try_recv() {
            match ev {
                DownloadEvent::Progress(gen_id, done, total)
                    if gen_id == self.preview.media.download_gen =>
                {
                    if let MediaPhase::Downloading {
                        downloaded,
                        total: t,
                        ..
                    } = &mut self.preview.media.phase
                    {
                        *downloaded = done;
                        *t = total;
                        changed = true;
                    }
                }
                DownloadEvent::Done(gen_id, result)
                    if gen_id == self.preview.media.download_gen =>
                {
                    match result {
                        Ok(temp) => {
                            let temp_path = temp.path().to_path_buf();
                            let (volume, muted) = (self.media_volume(), self.media_muted());
                            let proxy = self.link.proxy.clone();
                            self.preview.media.phase = MediaPhase::Loading;
                            self.preview.media.session.start(MediaStart {
                                path: temp_path,
                                temp: Some(temp),
                                volume,
                                muted,
                                looping: false,
                                autoplay: false,
                                proxy,
                            });
                        }
                        Err(reason) => {
                            self.preview.media.phase = MediaPhase::Failed(reason);
                        }
                    }
                    changed = true;
                }
                _ => {}
            }
        }

        // 2. 独立标签页会话事件
        while let Ok(ev) = self.preview.media.session.events_rx.try_recv() {
            let media = &mut self.preview.media;
            match ev {
                SessionEvent::Opened(gen_id, res) if gen_id == media.session.generation => {
                    match res {
                        Ok((info, first)) => {
                            media.session.info = Some(info);
                            media.session.snapshot = PlaybackSnapshot {
                                playing: false,
                                ended: false,
                                position_secs: 0.0,
                                duration_secs: info.duration_secs,
                            };
                            media.session.frame = first.map(Arc::new);
                            media.phase = MediaPhase::Ready;
                        }
                        Err(reason) => {
                            media.phase = MediaPhase::Failed(reason);
                        }
                    }
                    changed = true;
                }
                SessionEvent::Update(gen_id, snap, frame) if gen_id == media.session.generation => {
                    media.session.snapshot = snap;
                    if let Some(info) = &mut media.session.info
                        && snap.duration_secs > 0.0
                    {
                        info.duration_secs = snap.duration_secs;
                    }
                    if let Some(px) = frame {
                        media.session.frame = Some(Arc::new(px));
                    }
                    changed = true;
                }
                _ => {}
            }
        }

        // 3. Markdown 首帧截取结果
        while let Ok(ThumbEvent::Done(path, res)) = self.preview.media.thumb_rx.try_recv() {
            let slot = match res {
                Ok((info, frame)) => MediaThumbSlot::Ready {
                    info,
                    frame: frame.map(Arc::new),
                },
                Err(_) => MediaThumbSlot::Failed,
            };
            self.preview.markdown.loaded.push(path.clone());
            if self.preview.media.thumbs.len() >= MAX_THUMBS {
                self.preview
                    .media
                    .thumbs
                    .retain(|_, v| matches!(v, MediaThumbSlot::Loading));
            }
            self.preview.media.thumbs.insert(path, slot);
            changed = true;
        }

        // 4. Markdown 内嵌远端下载事件
        while let Ok(ev) = self.preview.media.embedded_dl_rx.try_recv() {
            let cur_gen = self.preview.media.embedded_dl_gen;
            let (volume, global_muted) = (self.media_volume(), self.media_muted());
            let proxy = self.link.proxy.clone();
            if let Some(emb) = &mut self.preview.media.embedded {
                match ev {
                    DownloadEvent::Progress(g, done, total) if g == cur_gen => {
                        if let Some((d, t, _)) = &mut emb.downloading {
                            *d = done;
                            *t = total;
                            changed = true;
                        }
                    }
                    DownloadEvent::Done(g, res) if g == cur_gen => {
                        emb.downloading = None;
                        match res {
                            Ok(temp) => {
                                let temp_path = temp.path().to_path_buf();
                                emb.loading = true;
                                let looping = emb.session.looping;
                                let muted = emb.muted || global_muted;
                                emb.session.start(MediaStart {
                                    path: temp_path,
                                    temp: Some(temp),
                                    volume,
                                    muted,
                                    looping,
                                    autoplay: true,
                                    proxy,
                                });
                            }
                            Err(reason) => {
                                emb.failed = Some(reason);
                            }
                        }
                        changed = true;
                    }
                    _ => {}
                }
            }
        }

        // 5. Markdown 内嵌会话事件
        if let Some(emb) = &mut self.preview.media.embedded {
            while let Ok(ev) = emb.session.events_rx.try_recv() {
                match ev {
                    SessionEvent::Opened(gen_id, res) if gen_id == emb.session.generation => {
                        emb.loading = false;
                        match res {
                            Ok((info, first)) => {
                                emb.session.info = Some(info);
                                emb.session.snapshot = PlaybackSnapshot {
                                    playing: true,
                                    ended: false,
                                    position_secs: 0.0,
                                    duration_secs: info.duration_secs,
                                };
                                emb.session.frame = first.map(Arc::new);
                                emb.failed = None;
                            }
                            Err(reason) => {
                                emb.failed = Some(reason);
                            }
                        }
                        changed = true;
                    }
                    SessionEvent::Update(gen_id, snap, frame)
                        if gen_id == emb.session.generation =>
                    {
                        emb.session.snapshot = snap;
                        if let Some(info) = &mut emb.session.info
                            && snap.duration_secs > 0.0
                        {
                            info.duration_secs = snap.duration_secs;
                        }
                        if let Some(px) = frame {
                            emb.session.frame = Some(Arc::new(px));
                        }
                        changed = true;
                    }
                    _ => {}
                }
            }
        }

        if changed {
            self.request_redraw();
        }
    }

    /// 触发下载当前远端媒体文件到本地临时文件后播放。
    pub(crate) fn start_media_download(&mut self) {
        let Some(path) = self.preview.media.path.clone() else {
            return;
        };
        let total = match self.preview.media.phase {
            MediaPhase::RemotePrompt { size } => size,
            _ => return,
        };
        self.preview.media.download_gen = self.preview.media.download_gen.wrapping_add(1);
        let gen_id = self.preview.media.download_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.preview.media.phase = MediaPhase::Downloading {
            downloaded: 0,
            total,
            cancel: Arc::clone(&cancel),
        };
        spawn_remote_download(
            path,
            total,
            gen_id,
            cancel,
            self.preview.media.download_tx.clone(),
            self.link.proxy.clone(),
        );
        self.request_redraw();
    }

    /// 取消正在进行的远端媒体文件下载。
    pub(crate) fn cancel_media_download(&mut self) {
        if let MediaPhase::Downloading { total, cancel, .. } = &self.preview.media.phase {
            cancel.store(true, Ordering::Relaxed);
            self.preview.media.download_gen = self.preview.media.download_gen.wrapping_add(1);
            self.preview.media.phase = MediaPhase::RemotePrompt { size: *total };
            self.request_redraw();
        }
    }

    /// 失败后重试打开当前媒体标签页。
    pub(crate) fn retry_media(&mut self) {
        if self.preview.media.doc.is_some() {
            self.preview.media.doc = None;
            self.advance_media();
            self.request_redraw();
        }
    }

    /// 按比例设置媒体播放目标物理尺寸（`embedded` 区分独立页与 Markdown 内嵌）。
    pub(crate) fn set_media_target_size(&mut self, embedded: bool, w: f32, h: f32) {
        let w = w.round().max(1.0) as u32;
        let h = h.round().max(1.0) as u32;
        if embedded {
            if let Some(emb) = &mut self.preview.media.embedded {
                emb.session.set_target_size(w, h);
            }
        } else {
            self.preview.media.session.set_target_size(w, h);
        }
    }

    /// 切换播放/暂停；若点击的是未激活的 Markdown 内嵌媒体则由 [`Self::activate_embedded_media`] 处理。
    pub(crate) fn toggle_media_play(&mut self, embedded: bool) {
        let starting = if embedded {
            let Some(emb) = &self.preview.media.embedded else {
                return;
            };
            !emb.session.snapshot.playing
        } else {
            if !matches!(self.preview.media.phase, MediaPhase::Ready) {
                return;
            }
            !self.preview.media.session.snapshot.playing
        };
        if starting {
            if embedded && self.preview.media.session.snapshot.playing {
                self.preview.media.session.snapshot.playing = false;
                self.preview.media.session.send(MediaCommand::Pause);
            } else if !embedded
                && let Some(emb) = &mut self.preview.media.embedded
                && emb.session.snapshot.playing
            {
                emb.session.snapshot.playing = false;
                emb.session.send(MediaCommand::Pause);
            }
        }
        let session = if embedded {
            let Some(emb) = &mut self.preview.media.embedded else {
                return;
            };
            &mut emb.session
        } else {
            &mut self.preview.media.session
        };
        if session.snapshot.playing {
            session.snapshot.playing = false;
            session.send(MediaCommand::Pause);
        } else {
            session.snapshot.playing = true;
            session.snapshot.ended = false;
            session.send(MediaCommand::Play);
        }
        self.request_redraw();
    }

    /// 跳转到指定比例 `fraction`（0.0 到 1.0）。
    pub(crate) fn seek_media_fraction(&mut self, embedded: bool, fraction: f32, commit: bool) {
        let session = if embedded {
            let Some(emb) = &mut self.preview.media.embedded else {
                return;
            };
            &mut emb.session
        } else {
            if !matches!(self.preview.media.phase, MediaPhase::Ready) {
                return;
            }
            &mut self.preview.media.session
        };
        let duration = session.info.map_or(0.0, |i| i.duration_secs);
        if duration <= 0.0 {
            return;
        }
        let target = f64::from(fraction.clamp(0.0, 1.0)) * duration;
        if commit {
            session.seeking = None;
            session.snapshot.position_secs = target;
            session.send(MediaCommand::Seek(target));
        } else {
            let should_send = session
                .seeking
                .is_none_or(|prev| (prev - target).abs() >= 0.25);
            session.seeking = Some(target);
            if should_send {
                session.send(MediaCommand::Seek(target));
            }
        }
        self.request_redraw();
    }

    /// 按相对偏移（秒）快进或快退。
    pub(crate) fn seek_media_relative(&mut self, embedded: bool, delta_secs: f64) {
        let session = if embedded {
            let Some(emb) = &mut self.preview.media.embedded else {
                return;
            };
            &mut emb.session
        } else {
            if !matches!(self.preview.media.phase, MediaPhase::Ready) {
                return;
            }
            &mut self.preview.media.session
        };
        let duration = session.info.map_or(0.0, |i| i.duration_secs);
        if duration <= 0.0 {
            return;
        }
        let target = (session.snapshot.position_secs + delta_secs).clamp(0.0, duration);
        session.seeking = None;
        session.snapshot.position_secs = target;
        session.send(MediaCommand::Seek(target));
        self.request_redraw();
    }

    /// 调整全局音量并同步到当前播放器与持久化状态。
    pub(crate) fn set_media_volume(&mut self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.update_state(move |state| {
            state.media_volume = Some(volume);
            state.media_muted = false;
        });
        self.preview
            .media
            .session
            .send(MediaCommand::SetVolume(volume));
        self.preview
            .media
            .session
            .send(MediaCommand::SetMuted(false));
        if let Some(emb) = &mut self.preview.media.embedded {
            emb.muted = false;
            emb.session.send(MediaCommand::SetVolume(volume));
            emb.session.send(MediaCommand::SetMuted(false));
        }
        self.request_redraw();
    }

    /// 切换静音状态；若是 Markdown 内嵌媒体则先切换其静音状态，同时在独立标签页下持久化全局静音。
    pub(crate) fn toggle_media_mute(&mut self, embedded: bool) {
        if embedded {
            let global_vol = self.media_volume();
            let global_muted = self.media_muted();
            let mut unmute_global = false;
            if let Some(emb) = &mut self.preview.media.embedded {
                let effective_muted = !(emb.muted || global_muted);
                emb.muted = effective_muted;
                emb.session.send(MediaCommand::SetMuted(effective_muted));
                if !effective_muted && global_muted {
                    unmute_global = true;
                    emb.session.send(MediaCommand::SetVolume(global_vol));
                }
            }
            if unmute_global {
                self.update_state(|state| state.media_muted = false);
            }
        } else {
            let next = !self.media_muted();
            self.update_state(move |state| state.media_muted = next);
            self.preview
                .media
                .session
                .send(MediaCommand::SetMuted(next));
        }
        self.request_redraw();
    }

    /// 切换到下一个播放倍速档位。
    pub(crate) fn cycle_media_rate(&mut self, embedded: bool) {
        let session = if embedded {
            let Some(emb) = &mut self.preview.media.embedded else {
                return;
            };
            &mut emb.session
        } else {
            &mut self.preview.media.session
        };
        let idx = SPEEDS
            .iter()
            .position(|&s| (s - session.rate).abs() < 0.01)
            .unwrap_or(2);
        let next = SPEEDS[(idx + 1) % SPEEDS.len()];
        session.rate = next;
        session.send(MediaCommand::SetRate(next));
        self.request_redraw();
    }

    /// 切换循环播放开关。
    pub(crate) fn toggle_media_loop(&mut self, embedded: bool) {
        let session = if embedded {
            let Some(emb) = &mut self.preview.media.embedded else {
                return;
            };
            &mut emb.session
        } else {
            &mut self.preview.media.session
        };
        let next = !session.looping;
        session.looping = next;
        session.send(MediaCommand::SetLooping(next));
        self.request_redraw();
    }

    /// 请求在后台截取 Markdown 内嵌音视频的首帧与元数据（仅本机文件；SSH 远端不自动下载）。
    pub(crate) fn request_markdown_media_thumb(&mut self, path: &Path, max_w: u32, max_h: u32) {
        if inlay_backend::is_remote(path) || self.preview.media.thumbs.contains_key(path) {
            return;
        }
        let path_buf = path.to_path_buf();
        self.preview
            .media
            .thumbs
            .insert(path_buf.clone(), MediaThumbSlot::Loading);
        let tx = self.preview.media.thumb_tx.clone();
        let proxy = self.link.proxy.clone();
        inlay_editor::background::spawn(move || {
            let res = inlay_preview::media::first_frame(&path_buf, max_w.max(1), max_h.max(1));
            if tx.send(ThumbEvent::Done(path_buf, res)).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        });
    }

    /// 激活并播放 Markdown 中的指定内嵌媒体块（全局单活：先停止独立标签与旧的内嵌会话）。
    pub(crate) fn activate_embedded_media(
        &mut self,
        doc: DocumentId,
        source: u32,
        path: PathBuf,
        looping: bool,
        muted: bool,
    ) {
        self.preview.markdown.focused = true;
        // 如果点的正是当前已激活的内嵌媒体，直接切换播放/暂停或重试。
        if let Some(emb) = &self.preview.media.embedded
            && emb.doc == doc
            && emb.source == source
            && emb.path == path
            && emb.failed.is_none()
            && !emb.loading
            && emb.downloading.is_none()
        {
            self.toggle_media_play(true);
            return;
        }

        // 停止独立标签页或旧的 Markdown 内嵌媒体，确保全局单活。
        if self.preview.media.session.snapshot.playing {
            self.toggle_media_play(false);
        }
        self.preview.media.stop_embedded();

        let volume = self.media_volume();
        let global_muted = self.media_muted();
        let mut session = MediaSession {
            looping,
            ..MediaSession::default()
        };
        let proxy = self.link.proxy.clone();

        if inlay_backend::is_remote(&path) {
            let gen_id = self.preview.media.embedded_dl_gen.wrapping_add(1);
            self.preview.media.embedded_dl_gen = gen_id;
            let total = 0;
            let cancel = Arc::new(AtomicBool::new(false));
            self.preview.media.embedded = Some(EmbeddedMedia {
                doc,
                source,
                path: path.clone(),
                session,
                visible: true,
                loading: false,
                downloading: Some((0, total, Arc::clone(&cancel))),
                failed: None,
                muted,
            });
            spawn_remote_download(
                path,
                total,
                gen_id,
                cancel,
                self.preview.media.embedded_dl_tx.clone(),
                proxy,
            );
        } else {
            session.start(MediaStart {
                path: path.clone(),
                temp: None,
                volume,
                muted: muted || global_muted,
                looping,
                autoplay: true,
                proxy,
            });
            self.preview.media.embedded = Some(EmbeddedMedia {
                doc,
                source,
                path,
                session,
                visible: true,
                loading: true,
                downloading: None,
                failed: None,
                muted,
            });
        }
        self.request_redraw();
    }

    /// 鼠标点击媒体控制栏上的按钮或轨道。
    pub(crate) fn press_media_control(
        &mut self,
        hit: MediaControlHit,
        rect: Rect,
        x: f32,
    ) -> Option<crate::app::Drag> {
        if hit.embedded {
            self.preview.markdown.focused = true;
        }
        match hit.control {
            MediaControl::TogglePlay | MediaControl::StageToggle => {
                self.toggle_media_play(hit.embedded);
                None
            }
            MediaControl::Mute => {
                self.toggle_media_mute(hit.embedded);
                None
            }
            MediaControl::Speed => {
                self.cycle_media_rate(hit.embedded);
                None
            }
            MediaControl::Loop => {
                self.toggle_media_loop(hit.embedded);
                None
            }
            MediaControl::Download => {
                if !hit.embedded {
                    self.start_media_download();
                }
                None
            }
            MediaControl::CancelDownload => {
                if hit.embedded {
                    self.preview.media.stop_embedded();
                    self.request_redraw();
                } else {
                    self.cancel_media_download();
                }
                None
            }
            MediaControl::SeekTrack => {
                let frac = ((x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
                self.seek_media_fraction(hit.embedded, frac, false);
                Some(crate::app::Drag::MediaSeek {
                    track: rect,
                    embedded: hit.embedded,
                })
            }
            MediaControl::VolumeTrack => {
                let vol = ((x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
                self.set_media_volume(vol);
                Some(crate::app::Drag::MediaVolume {
                    track: rect,
                    embedded: hit.embedded,
                })
            }
        }
    }

    /// 是否正在拖动进度条。
    pub(crate) fn is_dragging_media_seek(&self, embedded: bool) -> bool {
        matches!(
            self.pointer.drag,
            crate::app::Drag::MediaSeek { embedded: e, .. } if e == embedded
        )
    }

    /// 是否正在拖动音量条。
    pub(crate) fn is_dragging_media_volume(&self, embedded: bool) -> bool {
        matches!(
            self.pointer.drag,
            crate::app::Drag::MediaVolume { embedded: e, .. } if e == embedded
        )
    }

    /// 键盘操作当前活跃的音视频播放器（独立标签页或只读 Markdown 中正在激活的内嵌播放器）。
    pub(in crate::app) fn media_key(&mut self, key: &Key) -> bool {
        let standalone_ready = self
            .editor
            .active()
            .is_some_and(|d| matches!(d.unsupported, Some(Unsupported::Media(_))))
            && matches!(self.preview.media.phase, MediaPhase::Ready);
        let embedded_ready = !standalone_ready
            && !self.markdown_live()
            && self.markdown_focused()
            && self.preview.media.embedded.as_ref().is_some_and(|e| {
                e.visible && !e.loading && e.downloading.is_none() && e.failed.is_none()
            });

        if !standalone_ready && !embedded_ready {
            return false;
        }
        if self.pointer.modifiers.control_key()
            || self.pointer.modifiers.alt_key()
            || self.pointer.modifiers.super_key()
        {
            return false;
        }

        let no_mods = self.pointer.modifiers.is_empty();
        let embedded = embedded_ready;
        match key {
            Key::Named(NamedKey::Space) if no_mods => self.toggle_media_play(embedded),
            Key::Character(c) if c == " " && no_mods => self.toggle_media_play(embedded),
            Key::Named(NamedKey::ArrowLeft) if no_mods => {
                self.seek_media_relative(embedded, -SEEK_STEP_SECS);
            }
            Key::Named(NamedKey::ArrowRight) if no_mods => {
                self.seek_media_relative(embedded, SEEK_STEP_SECS);
            }
            Key::Named(NamedKey::ArrowUp) if no_mods => {
                self.set_media_volume(self.media_volume() + VOLUME_STEP);
            }
            Key::Named(NamedKey::ArrowDown) if no_mods => {
                self.set_media_volume(self.media_volume() - VOLUME_STEP);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("m") => {
                self.toggle_media_mute(embedded);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("l") => {
                self.toggle_media_loop(embedded);
            }
            _ => return false,
        }
        true
    }
}

/// 将秒数格式化为 `"MM:SS"` 或 `"H:MM:SS"`。
pub(crate) fn format_duration(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "00:00".to_owned();
    }
    let total = secs.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// 将播放倍速格式化为 `"1x"` / `"1.25x"` 形式。
pub(crate) fn format_speed(rate: f32) -> String {
    if (rate - rate.round()).abs() < 0.01 {
        format!("{}x", rate.round() as i32)
    } else if ((rate * 10.0) - (rate * 10.0).round()).abs() < 0.01 {
        format!("{rate:.1}x")
    } else {
        format!("{rate:.2}x")
    }
}

/// 生成供状态栏展示的简洁媒体摘要。
pub(crate) fn media_status_summary(path: &Path, info: &MediaInfo) -> String {
    let format = inlay_preview::media::format_label(path).unwrap_or("MEDIA");
    let duration = format_duration(info.duration_secs);
    if info.has_video && info.width > 0 && info.height > 0 {
        t!(
            "preview-media-status-video",
            format = format,
            width = info.width,
            height = info.height,
            duration = duration
        )
    } else {
        t!(
            "preview-media-status-audio",
            format = format,
            duration = duration
        )
    }
}

/// 返回下载提示文本，如 `"正在下载「clip.mp4」…（2.4 MB / 10.0 MB）"`。
pub(crate) fn downloading_label(name: &str, done: u64, total: u64) -> String {
    t!(
        "preview-media-downloading",
        name = name,
        done = size_text(done),
        total = size_text(total.max(done))
    )
}

fn spawn_remote_download(
    path: PathBuf,
    total: u64,
    gen_id: u64,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<DownloadEvent>,
    proxy: Option<crate::inlay::WindowProxy>,
) {
    let notify = move || {
        if let Some(proxy) = &proxy {
            let _ = proxy.send_event(UserEvent::ImageReady);
        }
    };
    inlay_editor::background::spawn_blocking(move || {
        let suffix = path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let mut temp = match tempfile::Builder::new()
            .prefix("inlay-media-")
            .suffix(&suffix)
            .tempfile()
        {
            Ok(file) => file,
            Err(err) => {
                let _ = tx.send(DownloadEvent::Done(gen_id, Err(err.to_string())));
                notify();
                return;
            }
        };

        let mut offset: u64 = 0;
        let known_total = if total > 0 {
            total
        } else {
            inlay_backend::fs::metadata(&path).map_or(0, |m| m.len)
        };
        loop {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            match inlay_backend::fs::read_range(&path, offset, DOWNLOAD_CHUNK) {
                Ok((bytes, eof)) => {
                    if !bytes.is_empty() {
                        if let Err(err) = temp.as_file_mut().write_all(&bytes) {
                            let _ = tx.send(DownloadEvent::Done(gen_id, Err(err.to_string())));
                            notify();
                            return;
                        }
                        offset += bytes.len() as u64;
                        let _ = tx.send(DownloadEvent::Progress(
                            gen_id,
                            offset,
                            known_total.max(offset),
                        ));
                        notify();
                    }
                    if eof || bytes.is_empty() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx.send(DownloadEvent::Done(gen_id, Err(err.to_string())));
                    notify();
                    return;
                }
            }
        }
        let _ = temp.as_file_mut().flush();
        let _ = tx.send(DownloadEvent::Done(gen_id, Ok(temp)));
        notify();
    });
}
