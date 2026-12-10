//! 音视频差异的播放协调：独立双播放器（单活互斥 + 同步播放）、合并差异内嵌单活播放、
//! `FFmpeg` 按需下载与重试以及键盘快捷键。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use inlay_editor::DocumentId;
use inlay_editor::diff_view::{DiffView, LEFT, MediaDiff, MediaSideState, RIGHT};
use inlay_i18n::t;
use winit::keyboard::{Key, NamedKey};

use super::fetch::{DiffFfmpegEvent, DiffFfmpegInstall};
use crate::app::preview::media::ffmpeg;
use crate::app::preview::media::session::{MediaCommand, MediaSession, MediaStart};
use crate::app::preview::media::{MediaControl, SPEEDS, VolumeState};
use crate::app::{App, DiffTarget, Focus, Hover, UserEvent};

/// 方向键快进/快退步长（秒）。
const SEEK_STEP_SECS: f64 = 5.0;
/// 方向键音量调节步长。
const VOLUME_STEP: f32 = 0.05;

/// 独立音视频差异标签中单侧的运行期播放状态。
pub(crate) struct DiffSidePlayer {
    pub(crate) path: PathBuf,
    pub(crate) signature: Option<String>,
    pub(crate) session: MediaSession,
    pub(crate) loading: bool,
    pub(crate) transcoding: bool,
    pub(crate) failed: Option<String>,
    /// 原生解码失败且本平台提供内置 `FFmpeg` 下载时为 `true`。
    pub(crate) offer_ffmpeg: bool,
    /// 本侧独立静音覆盖（开启同步播放时默认左侧静音、右侧跟随全局静音，用户仍可手动覆写）。
    pub(crate) muted: bool,
    /// 本侧独立音量（0.0..=1.0）。
    pub(crate) volume: f32,
}

impl DiffSidePlayer {
    pub(crate) fn is_ready(&self) -> bool {
        !self.loading && !self.transcoding && self.failed.is_none()
    }
}

/// 独立音视频差异标签的双侧播放器集合。
#[derive(Default)]
pub(crate) struct StandaloneDiffPlayers {
    pub(crate) key: Option<(DocumentId, Option<PathBuf>)>,
    pub(crate) sides: [Option<DiffSidePlayer>; 2],
    /// 最近一次交互的侧（空格/方向键在非同步模式下作用于该侧）。
    pub(crate) active_side: usize,
    /// 开启同步播放前各侧的静音状态，用于关闭同步时还原。
    pre_sync_muted: Option<[bool; 2]>,
    /// 同步期间的循环状态。延迟加载或重试的播放器也继承它。
    synced_looping: bool,
}

impl StandaloneDiffPlayers {
    pub(crate) fn matches(&self, doc_id: DocumentId, view: &DiffView) -> bool {
        self.key
            .as_ref()
            .is_some_and(|(id, path)| *id == doc_id && path.as_deref() == view.file_path())
    }

    pub(crate) fn reset(&mut self) {
        self.key = None;
        self.sides = [None, None];
        self.active_side = RIGHT;
        self.pre_sync_muted = None;
        self.synced_looping = false;
    }

    pub(crate) fn pause_all(&mut self) {
        for side in self.sides.iter_mut().flatten() {
            side.session.send(MediaCommand::Pause);
            side.session.snapshot.playing = false;
        }
    }

    fn set_synced_looping(&mut self, looping: bool) {
        self.synced_looping = looping;
        for side in self.sides.iter_mut().flatten() {
            side.session.set_looping(looping);
        }
    }
}

/// 合并差异中全局单活的内嵌音视频播放器。
pub(crate) struct CombinedMediaPlayer {
    pub(crate) doc: DocumentId,
    pub(crate) section_id: u32,
    pub(crate) side: usize,
    pub(crate) path: PathBuf,
    pub(crate) signature: Option<String>,
    pub(crate) session: MediaSession,
    pub(crate) loading: bool,
    pub(crate) transcoding: bool,
    pub(crate) failed: Option<String>,
    /// 原生解码失败且本平台提供内置 `FFmpeg` 下载时为 `true`。
    pub(crate) offer_ffmpeg: bool,
    pub(crate) muted: bool,
    pub(crate) visible: bool,
}

impl CombinedMediaPlayer {
    fn is_ready(&self) -> bool {
        !self.loading && !self.transcoding && self.failed.is_none()
    }
}

impl App {
    /// 暂停所有差异视图内的音视频播放（独立标签或合并差异标签打开其他媒体时互斥调用）。
    pub(crate) fn pause_diff_media_playback(&mut self) {
        self.diff.media.players.pause_all();
        if let Some(p) = &mut self.diff.media.combined_player {
            p.session.send(MediaCommand::Pause);
            p.session.snapshot.playing = false;
        }
    }

    /// 暂停应用内除差异视图之外的其他媒体（独立音视频标签、Markdown 内嵌媒体）。
    fn pause_other_app_media(&mut self) {
        self.preview.media.session.send(MediaCommand::Pause);
        self.preview.media.session.snapshot.playing = false;
        if let Some(emb) = &mut self.preview.media.embedded {
            emb.session.send(MediaCommand::Pause);
            emb.session.snapshot.playing = false;
        }
    }

    /// 检查并确保独立音视频差异标签的左右播放器会话与当前激活标签同步。
    pub(super) fn advance_standalone_diff_players(&mut self) {
        let active_av = self.editor.active().and_then(|doc| {
            let view = doc.diff.as_deref()?;
            let media = view.media.as_ref()?;
            if !media.is_audio_video() {
                return None;
            }
            let sync = media.sync_playback;
            let sides = [LEFT, RIGHT].map(|s| match &media.sides[s] {
                MediaSideState::AudioVideo { media: m, kind, .. } => Some((
                    m.path().to_path_buf(),
                    m.guard(),
                    *kind,
                    media.signatures[s].clone(),
                )),
                _ => None,
            });
            Some((
                (doc.id, view.file_path().map(Path::to_path_buf)),
                sync,
                sides,
            ))
        });

        let Some((key, sync, sides)) = active_av else {
            if self.diff.media.players.key.is_some() {
                self.diff.media.players.reset();
            }
            return;
        };

        if self.diff.media.players.key.as_ref() != Some(&key) {
            self.diff.media.players.reset();
            self.diff.media.players.key = Some(key);
            self.diff.media.players.active_side = if sides[RIGHT].is_some() { RIGHT } else { LEFT };
        }

        let volume = self.media_volume();
        let global_muted = self.media_muted();
        let shell = self.format.formatter.shell().clone();
        let proxy = self.link.proxy.clone();
        let looping = sync && self.diff.media.players.synced_looping;

        for side in [LEFT, RIGHT] {
            match &sides[side] {
                Some((path, guard, kind, signature)) => {
                    let needs_start = self.diff.media.players.sides[side]
                        .as_ref()
                        .is_none_or(|p| p.path != *path || p.signature != *signature);
                    if needs_start {
                        let muted = if sync && side == LEFT && sides[RIGHT].is_some() {
                            true
                        } else {
                            global_muted
                        };
                        let mut session = MediaSession::default();
                        session.start(MediaStart {
                            path: path.clone(),
                            temp: None,
                            guard: guard.clone(),
                            kind: *kind,
                            shell: shell.clone(),
                            volume,
                            muted,
                            looping,
                            autoplay: false,
                            proxy: proxy.clone(),
                        });
                        self.diff.media.players.sides[side] = Some(DiffSidePlayer {
                            path: path.clone(),
                            signature: signature.clone(),
                            session,
                            loading: true,
                            transcoding: false,
                            failed: None,
                            offer_ffmpeg: false,
                            muted,
                            volume,
                        });
                    }
                }
                None => {
                    self.diff.media.players.sides[side] = None;
                }
            }
        }
        // 若当前活跃侧尚未加载（如远端仅下载了另一侧或一侧被删除），自动落到已就绪的一侧。
        let active = self.diff.media.players.active_side;
        if self.diff.media.players.sides[active].is_none()
            && self.diff.media.players.sides[1 - active].is_some()
        {
            self.diff.media.players.active_side = 1 - active;
        }
    }

    /// 取消正在进行的指定侧音视频 `FFmpeg` 转码。
    pub(crate) fn cancel_diff_media_transcode(&mut self, side: usize) {
        if let Some(section_id) = self.combined_inside_id() {
            if let Some(cp) = &mut self.diff.media.combined_player
                && cp.section_id == section_id
                && cp.side == side
                && cp.transcoding
            {
                cp.session.transcode_cancel.store(true, Ordering::Relaxed);
                cp.session.reset();
                cp.loading = false;
                cp.transcoding = false;
                cp.failed = Some(t!("preview-media-transcode-canceled").to_owned());
                cp.offer_ffmpeg = false;
            }
            self.request_redraw();
            return;
        }
        if let Some(p) = &mut self.diff.media.players.sides[side]
            && p.transcoding
        {
            p.session.transcode_cancel.store(true, Ordering::Relaxed);
            p.session.reset();
            p.loading = false;
            p.transcoding = false;
            p.failed = Some(t!("preview-media-transcode-canceled").to_owned());
            p.offer_ffmpeg = false;
        }
        self.request_redraw();
    }

    /// 触发按需下载内置 `FFmpeg`，完成后自动重试失败的差异音视频播放器。
    pub(crate) fn install_diff_media_ffmpeg(&mut self) {
        if self.diff.media.ffmpeg_install.is_some() {
            return;
        }
        self.diff.media.ffmpeg_install_gen = self.diff.media.ffmpeg_install_gen.wrapping_add(1);
        let gen_id = self.diff.media.ffmpeg_install_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.diff.media.ffmpeg_install = Some(DiffFfmpegInstall {
            downloaded: 0,
            cancel: Arc::clone(&cancel),
        });
        let tx = self.diff.media.ffmpeg_tx.clone();
        let proxy = self.link.proxy.clone();
        let notify = move || {
            if let Some(proxy) = &proxy {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        };
        inlay_editor::background::spawn_blocking(move || {
            let res = ffmpeg::install(&cancel, |bytes| {
                let _ = tx.send(DiffFfmpegEvent::Progress(gen_id, bytes));
                notify();
            })
            .map(|_| ());
            let _ = tx.send(DiffFfmpegEvent::Done(gen_id, res));
            notify();
        });
        self.request_redraw();
    }

    /// 取消正在进行的内置 `FFmpeg` 下载。
    pub(crate) fn cancel_diff_media_ffmpeg_install(&mut self) {
        if let Some(install) = self.diff.media.ffmpeg_install.take() {
            install.cancel.store(true, Ordering::Relaxed);
            self.diff.media.ffmpeg_install_gen = self.diff.media.ffmpeg_install_gen.wrapping_add(1);
        }
        self.request_redraw();
    }

    /// 重试打开播放失败的指定侧音视频播放器（支持独立差异与合并差异）。
    pub(crate) fn retry_diff_media_player(&mut self, side: usize) {
        if let Some(section_id) = self.combined_inside_id() {
            if self
                .diff
                .media
                .combined_player
                .as_ref()
                .is_some_and(|cp| cp.section_id == section_id && cp.side == side)
            {
                self.retry_combined_diff_player();
            }
            return;
        }
        self.retry_standalone_diff_player(side);
    }

    pub(super) fn retry_standalone_diff_player(&mut self, side: usize) {
        self.diff.media.players.sides[side] = None;
        self.advance_standalone_diff_players();
        self.request_redraw();
    }

    pub(super) fn retry_combined_diff_player(&mut self) {
        let Some((doc_id, section_id, side)) = self
            .diff
            .media
            .combined_player
            .as_ref()
            .map(|cp| (cp.doc, cp.section_id, cp.side))
        else {
            return;
        };
        let target = self
            .diff_view_at_mut(doc_id, Some(section_id))
            .and_then(|v| {
                let m = v.media.as_ref()?;
                match &m.sides[side] {
                    MediaSideState::AudioVideo { media, kind, .. } => Some((
                        media.path().to_path_buf(),
                        media.guard(),
                        *kind,
                        m.signatures[side].clone(),
                    )),
                    _ => None,
                }
            });
        let Some((path, guard, kind, signature)) = target else {
            self.diff.media.combined_player = None;
            return;
        };
        // 重试将自动播放，先暂停应用内其他媒体以维持全局单活互斥。
        self.pause_other_app_media();
        self.diff.media.players.pause_all();

        let volume = self.media_volume();
        let muted = self.media_muted();
        let shell = self.format.formatter.shell().clone();
        let proxy = self.link.proxy.clone();
        let mut session = MediaSession::with_looping(false);
        session.start(MediaStart {
            path: path.clone(),
            temp: None,
            guard,
            kind,
            shell,
            volume,
            muted,
            looping: false,
            autoplay: true,
            proxy,
        });
        self.diff.media.combined_player = Some(CombinedMediaPlayer {
            doc: doc_id,
            section_id,
            side,
            path,
            signature,
            session,
            loading: true,
            transcoding: false,
            failed: None,
            offer_ffmpeg: false,
            muted,
            visible: true,
        });
        self.request_redraw();
    }

    /// 切换独立音视频差异的「同步播放」开关：开启时默认左侧静音防叠音、右侧保持出声并对齐进度。
    pub(crate) fn toggle_diff_media_sync(&mut self) {
        let Some(media) = self
            .editor
            .active_mut()
            .and_then(|d| d.diff.as_deref_mut())
            .and_then(|v| v.media.as_mut())
        else {
            return;
        };
        if !media.is_audio_video() || !media.has_both_sides() {
            return;
        }
        media.sync_playback = !media.sync_playback;
        let sync = media.sync_playback;
        if sync {
            let prev = [
                self.diff.media.players.sides[LEFT]
                    .as_ref()
                    .is_some_and(|p| p.muted),
                self.diff.media.players.sides[RIGHT]
                    .as_ref()
                    .is_some_and(|p| p.muted),
            ];
            self.diff.media.players.pre_sync_muted = Some(prev);
            // 同步播放时默认仅右栏出声防叠音，并把双侧进度对齐到当前活跃侧的位置。
            let active = self.diff.media.players.active_side;
            let anchor_pos = self.diff.media.players.sides[active]
                .as_ref()
                .map_or(0.0, |p| p.session.display_position());
            let playing = self.diff.media.players.sides[active]
                .as_ref()
                .is_some_and(|p| p.session.snapshot.playing);
            let anchor_rate = self.diff.media.players.sides[active]
                .as_ref()
                .map_or(1.0, |p| p.session.rate);
            let anchor_looping = self.diff.media.players.sides[active]
                .as_ref()
                .is_some_and(|p| p.session.looping);
            self.diff.media.players.set_synced_looping(anchor_looping);
            let global_muted = self.media_muted();
            for side in [LEFT, RIGHT] {
                if let Some(p) = &mut self.diff.media.players.sides[side] {
                    let muted = if side == LEFT { true } else { global_muted };
                    p.muted = muted;
                    p.session.send(MediaCommand::SetMuted(muted));
                    p.session.rate = anchor_rate;
                    p.session.send(MediaCommand::SetRate(anchor_rate));
                    let dur = p.session.info.map_or(0.0, |i| i.duration_secs);
                    let target = if dur > 0.0 {
                        anchor_pos.clamp(0.0, dur)
                    } else {
                        anchor_pos.max(0.0)
                    };
                    let at_end = dur > 0.0 && target >= dur - 0.05;
                    p.session.send(MediaCommand::Seek(target));
                    p.session.snapshot.position_secs = target;
                    p.session.snapshot.ended = at_end;
                    if playing && p.is_ready() && !at_end {
                        p.session.send(MediaCommand::Play);
                        p.session.snapshot.playing = true;
                    } else {
                        p.session.send(MediaCommand::Pause);
                        p.session.snapshot.playing = false;
                    }
                }
            }
        } else {
            // 退出同步模式时恢复各自静音状态，并保证单活（仅保留当前活跃侧继续播放）；
            // 切走标签再切回后 `pre_sync_muted` 为空，按全局静音还原。
            let global_muted = self.media_muted();
            let prev = self
                .diff
                .media
                .players
                .pre_sync_muted
                .take()
                .unwrap_or([global_muted, global_muted]);
            let active = self.diff.media.players.active_side;
            for side in [LEFT, RIGHT] {
                if let Some(p) = &mut self.diff.media.players.sides[side] {
                    p.muted = prev[side];
                    p.session.send(MediaCommand::SetMuted(prev[side]));
                    if side != active {
                        p.session.send(MediaCommand::Pause);
                        p.session.snapshot.playing = false;
                    }
                }
            }
        }
        self.request_redraw();
    }

    /// 独立音视频差异或合并差异内嵌音视频的控件点击处理。
    pub(crate) fn press_diff_media_control(&mut self, side: usize, control: MediaControl) {
        self.focus = Focus::Editor;
        if let Some(section_id) = self.combined_inside_id() {
            self.press_combined_media_control(section_id, side, control);
            return;
        }
        let sync = self
            .editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.sync_playback && m.has_both_sides());
        self.diff.media.players.active_side = side;

        match control {
            MediaControl::TogglePlay | MediaControl::StageToggle => {
                if sync {
                    if !self
                        .diff
                        .media
                        .players
                        .sides
                        .iter()
                        .flatten()
                        .any(DiffSidePlayer::is_ready)
                    {
                        return;
                    }
                } else if !self.diff.media.players.sides[side]
                    .as_ref()
                    .is_some_and(DiffSidePlayer::is_ready)
                {
                    return;
                }
                let is_playing = if sync {
                    self.diff
                        .media
                        .players
                        .sides
                        .iter()
                        .flatten()
                        .any(|p| p.session.snapshot.playing)
                } else {
                    self.diff.media.players.sides[side]
                        .as_ref()
                        .is_some_and(|p| p.session.snapshot.playing)
                };
                let want_play = !is_playing;
                if want_play {
                    self.pause_other_app_media();
                    if let Some(cp) = &mut self.diff.media.combined_player {
                        cp.session.send(MediaCommand::Pause);
                        cp.session.snapshot.playing = false;
                    }
                }
                if sync {
                    let all_ended = self
                        .diff
                        .media
                        .players
                        .sides
                        .iter()
                        .flatten()
                        .filter(|p| p.is_ready())
                        .all(|p| {
                            let dur = p.session.info.map_or(0.0, |i| i.duration_secs);
                            p.session.snapshot.ended
                                || (dur > 0.0 && p.session.display_position() >= dur - 0.05)
                        });
                    for s in [LEFT, RIGHT] {
                        if let Some(p) = &mut self.diff.media.players.sides[s]
                            && p.is_ready()
                        {
                            if want_play {
                                let dur = p.session.info.map_or(0.0, |i| i.duration_secs);
                                let at_end = p.session.snapshot.ended
                                    || (dur > 0.0 && p.session.display_position() >= dur - 0.05);
                                if all_ended {
                                    p.session.send(MediaCommand::Seek(0.0));
                                    p.session.snapshot.position_secs = 0.0;
                                    p.session.snapshot.ended = false;
                                    p.session.send(MediaCommand::Play);
                                    p.session.snapshot.playing = true;
                                } else if !at_end {
                                    p.session.snapshot.ended = false;
                                    p.session.send(MediaCommand::Play);
                                    p.session.snapshot.playing = true;
                                }
                            } else {
                                p.session.send(MediaCommand::Pause);
                                p.session.snapshot.playing = false;
                            }
                        }
                    }
                } else {
                    // 单活互斥：播放当前侧时自动暂停另一侧。
                    if want_play && let Some(other) = &mut self.diff.media.players.sides[1 - side] {
                        other.session.send(MediaCommand::Pause);
                        other.session.snapshot.playing = false;
                    }
                    if let Some(p) = &mut self.diff.media.players.sides[side] {
                        if want_play {
                            p.session.snapshot.ended = false;
                            p.session.send(MediaCommand::Play);
                            p.session.snapshot.playing = true;
                        } else {
                            p.session.send(MediaCommand::Pause);
                            p.session.snapshot.playing = false;
                        }
                    }
                }
            }
            MediaControl::Mute(_) => {
                if let Some(p) = &mut self.diff.media.players.sides[side] {
                    p.muted = !p.muted;
                    p.session.send(MediaCommand::SetMuted(p.muted));
                }
            }
            MediaControl::Speed => {
                let next = self.diff.media.players.sides[side]
                    .as_ref()
                    .map_or(1.0, |p| {
                        let cur = p.session.rate;
                        let idx = SPEEDS
                            .iter()
                            .position(|&r| (r - cur).abs() < 0.01)
                            .unwrap_or(2);
                        SPEEDS[(idx + 1) % SPEEDS.len()]
                    });
                let targets: &[usize] = if sync { &[LEFT, RIGHT] } else { &[side] };
                for &s in targets {
                    if let Some(p) = &mut self.diff.media.players.sides[s] {
                        p.session.rate = next;
                        p.session.send(MediaCommand::SetRate(next));
                    }
                }
            }
            MediaControl::Loop => {
                let players = &mut self.diff.media.players;
                if sync {
                    players.set_synced_looping(!players.synced_looping);
                } else if let Some(player) = &mut players.sides[side] {
                    player.session.set_looping(!player.session.looping);
                }
            }
            MediaControl::SeekTrack
            | MediaControl::VolumeTrack
            | MediaControl::Download
            | MediaControl::CancelDownload => {}
        }
        self.request_redraw();
    }

    /// 拖动或点击进度条跳转时间（按比例 `fraction` ∈ 0..=1）；同步模式下联动跳转两侧并同步播放/暂停态。
    pub(crate) fn seek_diff_media_fraction(&mut self, side: usize, fraction: f32, commit: bool) {
        let frac = f64::from(fraction.clamp(0.0, 1.0));
        if let Some(section_id) = self.combined_inside_id() {
            if let Some(cp) = &mut self.diff.media.combined_player
                && cp.section_id == section_id
                && cp.side == side
            {
                let dur = cp.session.info.map_or(0.0, |i| i.duration_secs);
                if dur > 0.0 {
                    let target = dur * frac;
                    if commit {
                        cp.session.seeking = None;
                        cp.session.snapshot.position_secs = target;
                        cp.session.snapshot.ended = target >= dur - 0.05;
                        cp.session.send(MediaCommand::Seek(target));
                    } else {
                        cp.session.seeking = Some(target);
                    }
                }
            }
            self.request_redraw();
            return;
        }

        let sync = self
            .editor
            .active()
            .and_then(|d| d.diff.as_deref())
            .and_then(|v| v.media.as_ref())
            .is_some_and(|m| m.sync_playback && m.has_both_sides());
        let anchor_dur = self.diff.media.players.sides[side]
            .as_ref()
            .and_then(|p| p.session.info)
            .map_or(0.0, |i| i.duration_secs);
        if anchor_dur <= 0.0 {
            return;
        }
        let target_secs = anchor_dur * frac;
        let any_playing = sync
            && commit
            && self
                .diff
                .media
                .players
                .sides
                .iter()
                .flatten()
                .any(|p| p.session.snapshot.playing);
        let targets: &[usize] = if sync { &[LEFT, RIGHT] } else { &[side] };
        for &s in targets {
            if let Some(p) = &mut self.diff.media.players.sides[s] {
                let dur = p.session.info.map_or(anchor_dur, |i| i.duration_secs);
                let clamped = if dur > 0.0 {
                    target_secs.clamp(0.0, dur)
                } else {
                    target_secs.max(0.0)
                };
                if commit {
                    let at_end = dur > 0.0 && clamped >= dur - 0.05;
                    p.session.seeking = None;
                    p.session.snapshot.position_secs = clamped;
                    p.session.snapshot.ended = at_end;
                    p.session.send(MediaCommand::Seek(clamped));
                    if sync && p.is_ready() {
                        if any_playing && !at_end && !p.session.snapshot.playing {
                            p.session.send(MediaCommand::Play);
                            p.session.snapshot.playing = true;
                        } else if at_end && p.session.snapshot.playing {
                            p.session.send(MediaCommand::Pause);
                            p.session.snapshot.playing = false;
                        }
                    }
                } else {
                    p.session.seeking = Some(clamped);
                }
            }
        }
        self.request_redraw();
    }

    /// 拖动音量条调节指定侧的音量。
    pub(crate) fn set_diff_media_volume(&mut self, side: usize, volume: f32) {
        let vol = volume.clamp(0.0, 1.0);
        if let Some(section_id) = self.combined_inside_id() {
            if let Some(cp) = &mut self.diff.media.combined_player
                && cp.section_id == section_id
                && cp.side == side
            {
                cp.session.send(MediaCommand::SetVolume(vol));
                if cp.muted {
                    cp.muted = false;
                    cp.session.send(MediaCommand::SetMuted(false));
                }
            }
            self.set_media_volume(vol);
            return;
        }
        if let Some(p) = &mut self.diff.media.players.sides[side] {
            p.volume = vol;
            p.session.send(MediaCommand::SetVolume(vol));
            if p.muted {
                p.muted = false;
                p.session.send(MediaCommand::SetMuted(false));
            }
        }
        self.request_redraw();
    }

    /// 在合并差异的音视频段中点击播放或操作控制栏（全局单活互斥）。
    fn press_combined_media_control(
        &mut self,
        section_id: u32,
        side: usize,
        control: MediaControl,
    ) {
        let already_active = self
            .diff
            .media
            .combined_player
            .as_ref()
            .is_some_and(|cp| cp.section_id == section_id && cp.side == side);

        if !already_active {
            if !matches!(
                control,
                MediaControl::TogglePlay | MediaControl::StageToggle
            ) {
                return;
            }
            let Some(doc_id) = self.combined_tab().map(|t| t.doc) else {
                return;
            };
            let target = self
                .editor
                .active()
                .and_then(|d| d.diff.as_deref())
                .and_then(|v| v.media.as_ref())
                .and_then(|m| match &m.sides[side] {
                    MediaSideState::AudioVideo { media, kind, .. } => Some((
                        media.path().to_path_buf(),
                        media.guard(),
                        *kind,
                        m.signatures[side].clone(),
                    )),
                    _ => None,
                });
            let Some((path, guard, kind, signature)) = target else {
                return;
            };
            // 全局单活：暂停其他媒体播放。
            self.pause_other_app_media();
            self.diff.media.players.pause_all();

            let volume = self.media_volume();
            let muted = self.media_muted();
            let shell = self.format.formatter.shell().clone();
            let proxy = self.link.proxy.clone();
            let mut session = MediaSession::with_looping(false);
            session.start(MediaStart {
                path: path.clone(),
                temp: None,
                guard,
                kind,
                shell,
                volume,
                muted,
                looping: false,
                autoplay: true,
                proxy,
            });
            self.diff.media.combined_player = Some(CombinedMediaPlayer {
                doc: doc_id,
                section_id,
                side,
                path,
                signature,
                session,
                loading: true,
                transcoding: false,
                failed: None,
                offer_ffmpeg: false,
                muted,
                visible: true,
            });
            self.request_redraw();
            return;
        }

        match control {
            MediaControl::TogglePlay | MediaControl::StageToggle => {
                let ready = self
                    .diff
                    .media
                    .combined_player
                    .as_ref()
                    .is_some_and(CombinedMediaPlayer::is_ready);
                if !ready {
                    return;
                }
                let want_play = self
                    .diff
                    .media
                    .combined_player
                    .as_ref()
                    .is_some_and(|cp| !cp.session.snapshot.playing);
                if want_play {
                    self.pause_other_app_media();
                    self.diff.media.players.pause_all();
                }
                if let Some(cp) = &mut self.diff.media.combined_player {
                    if want_play {
                        cp.session.snapshot.ended = false;
                        cp.session.send(MediaCommand::Play);
                        cp.session.snapshot.playing = true;
                    } else {
                        cp.session.send(MediaCommand::Pause);
                        cp.session.snapshot.playing = false;
                    }
                }
            }
            MediaControl::Mute(_) => {
                if let Some(cp) = &mut self.diff.media.combined_player {
                    cp.muted = !cp.muted;
                    cp.session.send(MediaCommand::SetMuted(cp.muted));
                }
            }
            MediaControl::Speed => {
                if let Some(cp) = &mut self.diff.media.combined_player {
                    let idx = SPEEDS
                        .iter()
                        .position(|&r| (r - cp.session.rate).abs() < 0.01)
                        .unwrap_or(2);
                    let next = SPEEDS[(idx + 1) % SPEEDS.len()];
                    cp.session.rate = next;
                    cp.session.send(MediaCommand::SetRate(next));
                }
            }
            MediaControl::Loop => {
                if let Some(cp) = &mut self.diff.media.combined_player {
                    cp.session.set_looping(!cp.session.looping);
                }
            }
            _ => {}
        }
        self.request_redraw();
    }

    /// 合并差异每帧绘制结束后检查内嵌单活播放器是否滚出视口：滚出视口时自动暂停。
    pub(crate) fn settle_combined_media_visibility(&mut self, seen: bool) {
        if let Some(cp) = &mut self.diff.media.combined_player {
            cp.visible = seen;
            if !seen && cp.session.snapshot.playing {
                cp.session.send(MediaCommand::Pause);
                cp.session.snapshot.playing = false;
            }
        }
    }

    /// 通知独立或内嵌音视频播放器更新目标视频帧分辨率（后台分屏或非当前文档时忽略）。
    pub(crate) fn set_diff_media_target_size(&mut self, side: usize, w: f32, h: f32) {
        if self.is_background_pane() {
            return;
        }
        let w = w.round().max(1.0) as u32;
        let h = h.round().max(1.0) as u32;
        if let Some(section_id) = self.combined_inside_id() {
            let tab_doc = self.combined_tab().map(|t| t.doc);
            if let Some(cp) = &mut self.diff.media.combined_player
                && tab_doc == Some(cp.doc)
                && cp.section_id == section_id
                && cp.side == side
            {
                cp.session.set_target_size(w, h);
            }
            return;
        }
        let matches_active = self.editor.active().is_some_and(|doc| {
            self.diff
                .media
                .players
                .key
                .as_ref()
                .is_some_and(|(id, _)| *id == doc.id)
        });
        if matches_active && let Some(p) = &mut self.diff.media.players.sides[side] {
            p.session.set_target_size(w, h);
        }
    }

    /// 合并差异的 `L` 作用于选中的可见播放器。独立差异优先让 `L` 操作悬停的循环按钮，
    /// 其余情况使用最近交互的一侧。
    pub(crate) fn diff_media_key(&mut self, key: &Key) -> bool {
        if self.pointer.modifiers.control_key()
            || self.pointer.modifiers.alt_key()
            || self.pointer.modifiers.super_key()
        {
            return false;
        }
        let loop_key = matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("l"));
        if self.combined_active() {
            return loop_key && self.toggle_current_combined_media_loop();
        }
        let is_av = self.editor.active().is_some_and(|doc| {
            doc.diff.as_deref().is_some_and(|view| {
                self.diff.media.players.matches(doc.id, view)
                    && view.media.as_ref().is_some_and(MediaDiff::is_audio_video)
            })
        });
        if !is_av {
            return false;
        }
        let mut side = self.diff.media.players.active_side;
        if loop_key
            && let Hover::Diff(target @ DiffTarget::MediaControl(hovered, MediaControl::Loop)) =
                self.pointer.hover
            && self.hits.diff.iter().any(|(rect, hit)| {
                *hit == target && rect.contains(self.pointer.mouse.0, self.pointer.mouse.1)
            })
        {
            side = hovered;
        }
        if !self.diff.media.players.sides[side]
            .as_ref()
            .is_some_and(DiffSidePlayer::is_ready)
        {
            if self.diff.media.players.sides[1 - side]
                .as_ref()
                .is_some_and(DiffSidePlayer::is_ready)
            {
                side = 1 - side;
                self.diff.media.players.active_side = side;
            } else {
                return false;
            }
        }
        let no_mods = self.pointer.modifiers.is_empty();
        match key {
            Key::Named(NamedKey::Space) if no_mods => {
                self.press_diff_media_control(side, MediaControl::TogglePlay);
            }
            Key::Character(c) if c == " " && no_mods => {
                self.press_diff_media_control(side, MediaControl::TogglePlay);
            }
            Key::Named(NamedKey::ArrowLeft) if no_mods => {
                self.seek_diff_media_relative(side, -SEEK_STEP_SECS);
            }
            Key::Named(NamedKey::ArrowRight) if no_mods => {
                self.seek_diff_media_relative(side, SEEK_STEP_SECS);
            }
            Key::Named(NamedKey::ArrowUp) if no_mods => {
                let vol = self.diff.media.players.sides[side]
                    .as_ref()
                    .map_or(1.0, |p| p.volume);
                self.set_diff_media_volume(side, vol + VOLUME_STEP);
            }
            Key::Named(NamedKey::ArrowDown) if no_mods => {
                let vol = self.diff.media.players.sides[side]
                    .as_ref()
                    .map_or(1.0, |p| p.volume);
                self.set_diff_media_volume(side, vol - VOLUME_STEP);
            }
            Key::Character(c) if c.eq_ignore_ascii_case("m") => {
                if let Some(player) = &self.diff.media.players.sides[side] {
                    let volume = VolumeState::new(player.volume, player.muted);
                    self.press_diff_media_control(side, MediaControl::Mute(volume));
                }
            }
            _ if loop_key => self.press_diff_media_control(side, MediaControl::Loop),
            _ => return false,
        }
        true
    }

    fn toggle_current_combined_media_loop(&mut self) -> bool {
        let Some(player) = self.diff.media.combined_player.as_ref() else {
            return false;
        };
        let on_current_section = self.combined_tab().is_some_and(|tab| {
            tab.doc == player.doc
                && tab
                    .current
                    .and_then(|i| tab.sections.get(i))
                    .is_some_and(|section| section.id == player.section_id && !section.folded)
        });
        if !on_current_section || !player.visible || !player.is_ready() {
            return false;
        }
        self.press_combined_media_control(player.section_id, player.side, MediaControl::Loop);
        true
    }

    fn seek_diff_media_relative(&mut self, side: usize, delta: f64) {
        let Some(p) = self.diff.media.players.sides[side].as_ref() else {
            return;
        };
        let dur = p.session.info.map_or(0.0, |i| i.duration_secs);
        if dur <= 0.0 {
            return;
        }
        let next = (p.session.display_position() + delta).clamp(0.0, dur);
        self.seek_diff_media_fraction(side, (next / dur) as f32, true);
    }
}
