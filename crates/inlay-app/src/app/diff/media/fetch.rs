//! 媒体差异的按需流式提取/下载、SVG 后台光栅化与异步事件轮询。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use inlay_editor::DocumentId;
use inlay_editor::diff_view::{LEFT, MediaDiffKind, MediaSideState, MediaSource, RIGHT};
use inlay_editor::git::parse_lfs_pointer;
use inlay_preview::image::Picture;
use inlay_preview::media::PlaybackSnapshot;
use inlay_preview::svg;

use super::{MediaTargetKey, prepare};
use crate::app::git::combined::Body;
use crate::app::preview::images::system_glyphs;
use crate::app::preview::media::ffmpeg;
use crate::app::preview::media::session::{MediaCommand, SessionEvent};
use crate::app::{App, UserEvent};

/// 差异音视频按需下载内置 `FFmpeg` 的状态。
pub(crate) struct DiffFfmpegInstall {
    pub(crate) downloaded: u64,
    pub(crate) cancel: Arc<AtomicBool>,
}

pub(super) enum DiffFfmpegEvent {
    Progress(u64, u64),
    Done(u64, Result<(), String>),
}

pub(super) enum FetchEvent {
    Progress {
        key: MediaTargetKey,
        gen_id: u64,
        downloaded: u64,
        total: u64,
    },
    Done {
        key: MediaTargetKey,
        gen_id: u64,
        result: Result<MediaSideState, String>,
    },
}

pub(super) struct ActiveFetch {
    pub(super) gen_id: u64,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) expected_signature: Option<String>,
}

pub(super) enum SvgRenderResult {
    Image(Picture),
    LfsPointer { oid: String, size: u64 },
    Failed(String),
}

pub(super) struct SvgRendered {
    pub(super) key: MediaTargetKey,
    pub(super) revision: u64,
    pub(super) result: SvgRenderResult,
}

impl App {
    /// 检查一个后台提取/下载任务对应的目标是否仍存在且仍处于 `Fetching`（且指纹一致）。
    pub(super) fn fetch_still_valid(
        &mut self,
        key: MediaTargetKey,
        expected_signature: &Option<String>,
    ) -> bool {
        self.with_diff_view_mut(key.doc, key.section, |view| {
            view.media.as_ref().is_some_and(|m| {
                matches!(m.sides[key.side], MediaSideState::Fetching { .. })
                    && m.signatures[key.side] == *expected_signature
            })
        })
        .unwrap_or(false)
    }

    /// 取消并清理已关闭标签、已移除段或刷新后指纹已变的残留提取任务。
    pub(super) fn prune_orphan_fetches(&mut self) {
        if self.diff.media.fetches.is_empty() {
            return;
        }
        let entries: Vec<(MediaTargetKey, Option<String>)> = self
            .diff
            .media
            .fetches
            .iter()
            .map(|(k, f)| (*k, f.expected_signature.clone()))
            .collect();
        for (key, expected_sig) in entries {
            if !self.fetch_still_valid(key, &expected_sig)
                && let Some(active) = self.diff.media.fetches.remove(&key)
            {
                active.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// 若 SVG 差异某侧尚未按最新文本版本号光栅化，则提交后台解析任务。
    pub(super) fn queue_svg_renders(&mut self, doc_id: DocumentId, section_id: Option<u32>) {
        let mut jobs = Vec::new();
        {
            let view = if let Some(sec_id) = section_id {
                self.combined_tab()
                    .filter(|t| t.doc == doc_id)
                    .and_then(|t| t.sections.iter().find(|s| s.id == sec_id))
                    .and_then(|s| match &s.body {
                        Body::Ready(v) => Some(v.as_ref()),
                        _ => None,
                    })
            } else {
                self.editor.document(doc_id).and_then(|d| d.diff.as_deref())
            };
            let Some(view) = view else {
                return;
            };
            let Some(media) = view.media.as_ref().filter(|m| m.kind == MediaDiffKind::Svg) else {
                return;
            };
            for side in [LEFT, RIGHT] {
                let s = view.side(side);
                if s.missing || media.sides[side].is_absent() {
                    continue;
                }
                let rev = s.revision();
                // 初始未编辑且已识别为未拉取 LFS 指针时无需尝试 SVG XML 解析。
                if rev == 0 && matches!(media.sides[side], MediaSideState::LfsPointer { .. }) {
                    continue;
                }
                let key = MediaTargetKey {
                    doc: doc_id,
                    section: section_id,
                    side,
                };
                if media.svg_revisions[side] == Some(rev)
                    || self.diff.media.svg_pending.contains(&(key, rev))
                {
                    continue;
                }
                jobs.push((key, rev, s.text.clone(), media.svg_base.clone()));
            }
        }
        for (key, rev, rope, base) in jobs {
            self.diff.media.svg_pending.insert((key, rev));
            let tx = self.diff.media.svg_tx.clone();
            let proxy = self.link.proxy.clone();
            inlay_editor::background::spawn(move || {
                let text = rope.to_string();
                let result = if let Some(ptr) = parse_lfs_pointer(text.as_bytes()) {
                    SvgRenderResult::LfsPointer {
                        oid: ptr.oid,
                        size: ptr.size,
                    }
                } else {
                    match svg::load(&text, base.as_deref(), Some(system_glyphs())) {
                        Ok(pic) => SvgRenderResult::Image(pic),
                        Err(reason) => SvgRenderResult::Failed(reason),
                    }
                };
                let _ = tx.send(SvgRendered {
                    key,
                    revision: rev,
                    result,
                });
                if let Some(proxy) = proxy {
                    let _ = proxy.send_event(UserEvent::ImageReady);
                }
            });
        }
    }

    /// 轮询按需提取/下载进度、SVG 视觉光栅化结果和独立/内嵌音视频播放会话事件。
    pub(crate) fn poll_diff_media(&mut self) {
        let mut changed = false;

        // 1. 流式提取/下载进度与完成事件
        let mut fetch_events = Vec::new();
        while let Ok(ev) = self.diff.media.fetch_rx.try_recv() {
            fetch_events.push(ev);
        }
        for ev in fetch_events {
            match ev {
                FetchEvent::Progress {
                    key,
                    gen_id,
                    downloaded,
                    total,
                } => {
                    let Some(expected_sig) = self
                        .diff
                        .media
                        .fetches
                        .get(&key)
                        .filter(|f| f.gen_id == gen_id)
                        .map(|f| f.expected_signature.clone())
                    else {
                        continue;
                    };
                    let updated = self
                        .with_diff_view_mut(key.doc, key.section, |view| {
                            if let Some(media) = &mut view.media
                                && media.signatures[key.side] == expected_sig
                                && let MediaSideState::Fetching {
                                    downloaded: d,
                                    total: t,
                                    ..
                                } = &mut media.sides[key.side]
                            {
                                *d = downloaded;
                                *t = total.max(downloaded);
                                return true;
                            }
                            false
                        })
                        .unwrap_or(false);
                    if updated {
                        changed = true;
                        if key.section.is_some() && self.combined_active() {
                            self.clamp_scroll();
                        }
                    }
                }
                FetchEvent::Done {
                    key,
                    gen_id,
                    result,
                } => {
                    let Some(expected_sig) = self
                        .diff
                        .media
                        .fetches
                        .get(&key)
                        .filter(|f| f.gen_id == gen_id)
                        .map(|f| f.expected_signature.clone())
                    else {
                        continue;
                    };
                    self.diff.media.fetches.remove(&key);
                    let mut result = Some(result);
                    let updated = self
                        .with_diff_view_mut(key.doc, key.section, |view| {
                            let Some(media) = &mut view.media else {
                                return false;
                            };
                            if media.signatures[key.side] != expected_sig {
                                return false;
                            }
                            let MediaSideState::Fetching {
                                total,
                                remote,
                                source,
                                ..
                            } = &media.sides[key.side]
                            else {
                                return false;
                            };
                            let fallback = Some((*total, *remote, source.clone()));
                            media.sides[key.side] = match result.take().expect("result once") {
                                Ok(state) => state,
                                Err(reason) => MediaSideState::Failed {
                                    reason,
                                    retry: fallback,
                                },
                            };
                            true
                        })
                        .unwrap_or(false);
                    if updated {
                        changed = true;
                        if key.section.is_some() && self.combined_active() {
                            self.clamp_scroll();
                        }
                    }
                }
            }
        }

        // 2. SVG 后台渲染结果
        let mut svg_events = Vec::new();
        while let Ok(ev) = self.diff.media.svg_rx.try_recv() {
            svg_events.push(ev);
        }
        for ev in svg_events {
            self.diff.media.svg_pending.remove(&(ev.key, ev.revision));
            let mut result = Some(ev.result);
            let updated = self
                .with_diff_view_mut(ev.key.doc, ev.key.section, |view| {
                    let current_rev = view.side(ev.key.side).revision();
                    if current_rev != ev.revision {
                        return false;
                    }
                    if let Some(media) = &mut view.media {
                        media.svg_revisions[ev.key.side] = Some(ev.revision);
                        media.sides[ev.key.side] = match result.take().expect("svg result once") {
                            SvgRenderResult::Image(pic) => MediaSideState::Image(Arc::new(pic)),
                            SvgRenderResult::LfsPointer { oid, size } => {
                                MediaSideState::LfsPointer { oid, size }
                            }
                            SvgRenderResult::Failed(reason) => MediaSideState::Failed {
                                reason,
                                retry: None,
                            },
                        };
                        return true;
                    }
                    false
                })
                .unwrap_or(false);
            if updated {
                changed = true;
                if ev.key.section.is_some() && self.combined_active() {
                    self.clamp_scroll();
                }
            }
        }

        // 3. 独立音视频差异双播放器会话事件
        for side in [LEFT, RIGHT] {
            if let Some(player) = &mut self.diff.media.players.sides[side] {
                while let Ok(ev) = player.session.events_rx.try_recv() {
                    match ev {
                        SessionEvent::Transcoding(g) if g == player.session.generation => {
                            player.transcoding = true;
                            changed = true;
                        }
                        SessionEvent::Opened(g, res) if g == player.session.generation => {
                            player.loading = false;
                            player.transcoding = false;
                            match res {
                                Ok((info, first)) => {
                                    player.session.info = Some(info);
                                    player.session.snapshot = PlaybackSnapshot {
                                        playing: false,
                                        ended: false,
                                        position_secs: 0.0,
                                        duration_secs: info.duration_secs,
                                    };
                                    player.session.frame = first.map(Arc::new);
                                    player.failed = None;
                                    player.offer_ffmpeg = false;
                                }
                                Err((reason, offer_ffmpeg)) => {
                                    player.failed = Some(reason);
                                    player.offer_ffmpeg = offer_ffmpeg;
                                }
                            }
                            changed = true;
                        }
                        SessionEvent::Update(g, snap, frame) if g == player.session.generation => {
                            player.session.snapshot = snap;
                            if let Some(info) = &mut player.session.info
                                && snap.duration_secs > 0.0
                            {
                                info.duration_secs = snap.duration_secs;
                            }
                            if let Some(px) = frame {
                                player.session.frame = Some(Arc::new(px));
                            }
                            changed = true;
                        }
                        _ => {}
                    }
                }
            }
        }

        // 4. 合并差异内嵌单活播放器事件
        if let Some(cp) = &mut self.diff.media.combined_player {
            while let Ok(ev) = cp.session.events_rx.try_recv() {
                match ev {
                    SessionEvent::Transcoding(g) if g == cp.session.generation => {
                        cp.transcoding = true;
                        changed = true;
                    }
                    SessionEvent::Opened(g, res) if g == cp.session.generation => {
                        cp.loading = false;
                        cp.transcoding = false;
                        match res {
                            Ok((info, first)) => {
                                let should_play = cp.visible;
                                if !should_play {
                                    cp.session.send(MediaCommand::Pause);
                                }
                                cp.session.info = Some(info);
                                cp.session.snapshot = PlaybackSnapshot {
                                    playing: should_play,
                                    ended: false,
                                    position_secs: 0.0,
                                    duration_secs: info.duration_secs,
                                };
                                cp.session.frame = first.map(Arc::new);
                                cp.failed = None;
                                cp.offer_ffmpeg = false;
                            }
                            Err((reason, offer_ffmpeg)) => {
                                cp.failed = Some(reason);
                                cp.offer_ffmpeg = offer_ffmpeg;
                            }
                        }
                        changed = true;
                    }
                    SessionEvent::Update(g, snap, frame) if g == cp.session.generation => {
                        cp.session.snapshot = snap;
                        if let Some(info) = &mut cp.session.info
                            && snap.duration_secs > 0.0
                        {
                            info.duration_secs = snap.duration_secs;
                        }
                        if let Some(px) = frame {
                            cp.session.frame = Some(Arc::new(px));
                        }
                        changed = true;
                    }
                    _ => {}
                }
            }
        }

        // 5. 内置 FFmpeg 按需下载事件
        let mut ffmpeg_events = Vec::new();
        while let Ok(ev) = self.diff.media.ffmpeg_rx.try_recv() {
            ffmpeg_events.push(ev);
        }
        let mut retry_after_ffmpeg = false;
        for ev in ffmpeg_events {
            let cur_gen = self.diff.media.ffmpeg_install_gen;
            match ev {
                DiffFfmpegEvent::Progress(g, bytes) if g == cur_gen => {
                    if let Some(install) = &mut self.diff.media.ffmpeg_install {
                        install.downloaded = bytes;
                        changed = true;
                    }
                }
                DiffFfmpegEvent::Done(g, res) if g == cur_gen => {
                    self.diff.media.ffmpeg_install = None;
                    match res {
                        Ok(()) => {
                            retry_after_ffmpeg = true;
                        }
                        Err(reason) => {
                            let offer = ffmpeg::download_url().is_some();
                            for p in self.diff.media.players.sides.iter_mut().flatten() {
                                if p.offer_ffmpeg {
                                    p.failed = Some(reason.clone());
                                    p.offer_ffmpeg = offer;
                                }
                            }
                            if let Some(cp) = &mut self.diff.media.combined_player
                                && cp.offer_ffmpeg
                            {
                                cp.failed = Some(reason);
                                cp.offer_ffmpeg = offer;
                            }
                        }
                    }
                    changed = true;
                }
                _ => {}
            }
        }
        if retry_after_ffmpeg {
            for side in [LEFT, RIGHT] {
                if self.diff.media.players.sides[side]
                    .as_ref()
                    .is_some_and(|p| p.failed.is_some())
                {
                    self.retry_standalone_diff_player(side);
                }
            }
            if self
                .diff
                .media
                .combined_player
                .as_ref()
                .is_some_and(|cp| cp.failed.is_some())
            {
                self.retry_combined_diff_player();
            }
        }

        if changed {
            self.request_redraw();
        }
    }

    /// 触发单侧媒体的后台流式提取或远端下载（支持独立差异与合并差异）。
    pub(crate) fn start_diff_media_fetch(&mut self, side: usize) {
        let Some((doc_id, section_id)) = self.active_diff_media_scope() else {
            return;
        };
        let key = MediaTargetKey {
            doc: doc_id,
            section: section_id,
            side,
        };
        let extracted = {
            let Some(view) = self.editor.active_mut().and_then(|d| d.diff.as_deref_mut()) else {
                return;
            };
            let Some(media) = &mut view.media else {
                return;
            };
            let kind = media.kind;
            let info = match &media.sides[side] {
                MediaSideState::NeedsFetch {
                    size,
                    remote,
                    source,
                } => Some((*size, *remote, source.clone())),
                MediaSideState::Failed {
                    retry: Some((size, remote, source)),
                    ..
                } => Some((*size, *remote, source.clone())),
                _ => None,
            };
            let Some((size, remote, source)) = info else {
                return;
            };
            media.sides[side] = MediaSideState::Fetching {
                downloaded: 0,
                total: size,
                remote,
                source: source.clone(),
            };
            let signature = media.signatures[side].clone();
            (kind, size, source, signature)
        };
        let (kind, size, source, expected_signature) = extracted;

        if let Some(prev) = self.diff.media.fetches.remove(&key) {
            prev.cancel.store(true, Ordering::Relaxed);
        }
        self.diff.media.fetch_gen = self.diff.media.fetch_gen.wrapping_add(1);
        let gen_id = self.diff.media.fetch_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.diff.media.fetches.insert(
            key,
            ActiveFetch {
                gen_id,
                cancel: Arc::clone(&cancel),
                expected_signature,
            },
        );
        let tx = self.diff.media.fetch_tx.clone();
        let proxy = self.link.proxy.clone();
        let shell = self.format.formatter.shell().clone();
        let needs_git = matches!(source, MediaSource::GitBlob { .. });

        let notify = move || {
            if let Some(proxy) = &proxy {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        };

        if needs_git {
            self.spawn_git(UserEvent::ImageReady, move |tool| {
                let result = match tool {
                    Ok(git) => prepare::fetch_media_side(
                        Some(&git),
                        &source,
                        kind,
                        size,
                        Some(&shell),
                        &cancel,
                        |done| {
                            let _ = tx.send(FetchEvent::Progress {
                                key,
                                gen_id,
                                downloaded: done,
                                total: size.max(done),
                            });
                            notify();
                        },
                    ),
                    Err(e) => Err(crate::app::git::unusable(&e)),
                };
                let _ = tx.send(FetchEvent::Done {
                    key,
                    gen_id,
                    result,
                });
                notify();
            });
        } else {
            inlay_editor::background::spawn_blocking(move || {
                let result = prepare::fetch_media_side(
                    None,
                    &source,
                    kind,
                    size,
                    Some(&shell),
                    &cancel,
                    |done| {
                        let _ = tx.send(FetchEvent::Progress {
                            key,
                            gen_id,
                            downloaded: done,
                            total: size.max(done),
                        });
                        notify();
                    },
                );
                let _ = tx.send(FetchEvent::Done {
                    key,
                    gen_id,
                    result,
                });
                notify();
            });
        }
        self.request_redraw();
    }

    /// 取消正在进行的单侧媒体流式提取或下载，回退到待确认状态。
    pub(crate) fn cancel_diff_media_fetch(&mut self, side: usize) {
        let Some((doc_id, section_id)) = self.active_diff_media_scope() else {
            return;
        };
        let key = MediaTargetKey {
            doc: doc_id,
            section: section_id,
            side,
        };
        if let Some(active) = self.diff.media.fetches.remove(&key) {
            active.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(media) = self
            .editor
            .active_mut()
            .and_then(|d| d.diff.as_deref_mut())
            .and_then(|v| v.media.as_mut())
            && let MediaSideState::Fetching {
                total,
                remote,
                source,
                ..
            } = &media.sides[side]
        {
            media.sides[side] = MediaSideState::NeedsFetch {
                size: *total,
                remote: *remote,
                source: source.clone(),
            };
        }
        self.request_redraw();
    }
}
