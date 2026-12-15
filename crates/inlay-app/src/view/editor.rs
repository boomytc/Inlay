//! 编辑区绘制：行号、各类高亮、选区、语法着色和光标，只绘制可见行。
//!
//! 此外还负责图片与 SVG 的预览、无法显示文本时的说明页，以及没有打开文件时的欢迎页。

mod area;
mod caret;
mod glyphs;
mod hex;
pub(super) mod hint;
mod minimap;
mod picture;
mod placeholder;
pub(super) mod places;
mod ruler;
mod sticky;

pub(in crate::view) use area::{blame_ages, draw_blame_cell};

use area::draw_text_area;
pub(super) use caret::*;
pub(super) use glyphs::*;
use inlay_git::log::LogView;
pub(crate) use minimap::MinimapCache;
pub(in crate::view) use picture::*;
pub(in crate::view) use placeholder::draw_waiting;
pub(in crate::view) use placeholder::*;
pub(crate) use ruler::*;
use sticky::*;
pub(in crate::view) use sticky::{draw_pinned_rows, draw_pinned_shadow, pinned_height};

use std::fmt::Write as _;
use std::ops::{ControlFlow, Range};
use std::sync::Arc;

use inlay_core::text::{self, Columns, MAX_LINE_BYTES, MAX_LINE_CHARS};
use inlay_core::{Indent, Lines, Selection, movement};
use inlay_editor::PictureState;
use inlay_editor::Unsupported;
use inlay_i18n::t;
use inlay_preview::image::Source;
use inlay_syntax::TokenKind;
use ropey::RopeSlice;

use super::*;
use crate::app::{BraceKey, Focus, MARK_W, PlaceholderAction, fold_column, mark_x, ruler_rows};
use crate::layout::{GIT_LANE, MARK_LANE, Ruler, editor_content_height};
use crate::system;

/// 每帧最多解析括号对的行数（行）。
///
/// 取自调参：跳到长文件靠后的位置时解析分多帧完成，期间界面保持响应。
pub(super) const BRACKET_BUDGET: usize = 4_000;

/// 查找匹配括号时，向前或向后最多扫描的字符数（字符）。
///
/// 超出该范围仍未找到时视为没有配对的括号，限定光标移动后单次查找的耗时。
const BRACE_SCAN_LIMIT: usize = 20_000;

/// 绘制编辑区：当前标签是文本时绘制文本区（见 `area`）。
///
/// 当前标签是图片、SVG、Markdown 的预览或无法显示的文件时，改为绘制相应的预览或说明；
/// 没有标签时绘制开始页或欢迎页。
pub(super) fn draw_editor(app: &mut App, frame: &mut Frame<'_>) {
    // 文字区自己裁剪，悬停卡片等可以伸出编辑区；其余视图（开始页、预览、差异、日志、十六进制）
    // 都裁剪在编辑区内，终端最大化后编辑区为零宽、零高时一点也不画。
    let area = app.layout.editor;
    if let Some(index) = frame.within(area, |frame| draw_surface(app, frame)) {
        draw_text_area(app, frame, index);
    }
}

/// 绘制编辑区中文字区以外的视图；当前标签显示文字时不绘制，返回它的下标。
fn draw_surface(app: &mut App, frame: &mut Frame<'_>) -> Option<usize> {
    // Markdown、PDF、表格预览绘制时重新填充；预览不显示时若仍保留，滚轮和点击事件会被旧坐标误收。
    app.preview.markdown.area = Rect::default();
    app.preview.pdf.area = Rect::default();
    app.preview.pdf.page = None;
    app.preview.pdf.strip = Rect::default();
    app.preview.table_layout.clear_geometry();
    app.hits.latex_status = Rect::default();

    if app.setup.open && app.setup.overlay {
        let area = app.layout.editor;
        frame.rect(area, app.palette.editor_bg);
        workspace::start::draw(app, frame);
        return None;
    }

    let Some(index) = app.editor.active else {
        // 没有标签：释放缩放后的预览缓存，避免继续占用内存。
        app.preview.picture_cache = None;
        // 没有打开目录时显示开始页（打开、新建、最近目录）；打开了目录但没有标签时显示
        // 欢迎页（常用操作及其快捷键）。
        if app.editor.workspace.is_none() {
            workspace::start::draw(app, frame);
        } else if app.restoring_tabs() {
            let area = app.layout.editor;
            draw_waiting(app, frame, area, t!("workspace-restoring-tabs"));
        } else {
            draw_welcome(app, frame);
        }
        return None;
    };

    match app.editor.documents[index].picture.clone() {
        Some(PictureState::Ready(picture)) => {
            let id = app.editor.documents[index].id;
            let area = app.layout.editor;
            draw_picture(app, frame, id, &picture, area);
            return None;
        }
        // 仍在后台解码时留空，解码完成后重新绘制。
        Some(PictureState::Loading) => return None,
        Some(PictureState::Failed(reason)) => {
            app.preview.picture_cache = None;
            let message = t!("editor-preview-failed", reason = reason);
            draw_placeholder(
                app,
                frame,
                message,
                &[(PlaceholderAction::ShowSource, t!("editor-show-source"))],
            );
            return None;
        }
        None => {}
    }
    // SVG 分栏在窄窗口下临时退回预览：复用分栏已渲染的图占满编辑区。
    if app.editor.documents[index].preview_kind() == Some(inlay_editor::PreviewKind::Svg)
        && app.effective_preview_mode() == Some(inlay_editor::PreviewMode::Preview)
    {
        let id = app.editor.documents[index].id;
        let area = app.layout.editor;
        if app.preview.split.doc == Some(id) {
            if let Some(picture) = app.preview.split.picture.clone() {
                draw_picture(app, frame, id, &picture, area);
                if let Some(reason) = app.preview.split.error.clone() {
                    draw_split_error(app, frame, area, &reason);
                }
            } else if let Some(reason) = app.preview.split.error.clone() {
                app.preview.picture_cache = None;
                let message = t!("editor-preview-failed", reason = reason);
                draw_placeholder(
                    app,
                    frame,
                    message,
                    &[(PlaceholderAction::ShowSource, t!("editor-show-source"))],
                );
            }
        }
        return None;
    }
    // docx、EPUB：显示转换成 Markdown 后排版的阅读视图；读取或转换失败时说明原因。
    if (app.editor.documents[index].unsupported.as_ref())
        .is_some_and(Unsupported::reads_as_markdown)
    {
        match app.preview.markdown.failed.clone() {
            Some(reason) => {
                use PlaceholderAction::*;
                let message = t!("editor-preview-failed", reason = reason);
                let actions = [
                    (Retry, t!("editor-retry")),
                    (OpenWithDefaultApp, t!("common-open-with-default-app")),
                ];
                draw_placeholder(app, frame, message, &actions);
            }
            None => {
                let area = app.layout.editor;
                super::preview::markdown::draw(app, frame, area);
            }
        }
        return None;
    }
    // 阅读标签：内容取回之前提示正在读取，未能取回时说明并给出重试和在浏览器中查看的按钮，
    // 取回后显示排版后的 Markdown。
    if let Some(reading) = app.editor.documents[index].reading.clone() {
        match reading {
            inlay_editor::Reading::Loading => {
                let name = app.editor.documents[index].name().into_owned();
                draw_placeholder(app, frame, t!("editor-reading", name = name), &[]);
            }
            inlay_editor::Reading::Failed => {
                use PlaceholderAction::*;
                let name = app.editor.documents[index].name().into_owned();
                let actions = [
                    (Retry, t!("editor-retry")),
                    (OpenInBrowser, t!("editor-open-in-browser")),
                ];
                draw_placeholder(
                    app,
                    frame,
                    t!("editor-reading-failed", name = name),
                    &actions,
                );
            }
            inlay_editor::Reading::Ready(_) => {
                let area = app.layout.editor;
                super::preview::markdown::draw(app, frame, area);
            }
        }
        return None;
    }
    // PDF：逐页显示；打开失败时说明原因。
    if app.editor.documents[index].unsupported == Some(Unsupported::Pdf) {
        match app.preview.pdf.pages.clone() {
            Some(Err(reason)) => {
                use PlaceholderAction::*;
                let message = t!("editor-preview-failed", reason = reason);
                let actions = [
                    (Retry, t!("editor-retry")),
                    (OpenWithDefaultApp, t!("common-open-with-default-app")),
                ];
                draw_placeholder(app, frame, message, &actions);
            }
            _ => {
                let area = app.layout.editor;
                super::preview::pdf::draw(app, frame, area);
            }
        }
        return None;
    }
    let doc = &app.editor.documents[index];
    if let Some(view) = doc
        .table
        .as_deref()
        .filter(|_| app.shown_table_area() == Some(app.layout.editor))
    {
        let workbook = doc.unsupported.is_some();
        match &view.state {
            inlay_editor::TableState::Ready(_) => {
                let area = app.layout.editor;
                super::preview::table::draw(app, frame, index, area);
            }
            // 仍在后台读取时留空，读取完成后重新绘制。
            inlay_editor::TableState::Loading => {}
            inlay_editor::TableState::Failed(reason) => {
                use PlaceholderAction::*;
                let message = t!("editor-preview-failed", reason = reason.clone());
                let actions: &[(PlaceholderAction, &str)] = if workbook {
                    &[
                        (Retry, t!("editor-retry")),
                        (OpenWithDefaultApp, t!("common-open-with-default-app")),
                    ]
                } else {
                    &[(ShowSource, t!("editor-show-source"))]
                };
                draw_placeholder(app, frame, message, actions);
            }
        }
        return None;
    }
    let doc = &app.editor.documents[index];
    if doc
        .preview_kind()
        .is_some_and(inlay_editor::PreviewKind::typeset)
        && app.effective_preview_mode() == Some(inlay_editor::PreviewMode::Preview)
    {
        let area = app.layout.editor;
        if doc.preview_kind() == Some(inlay_editor::PreviewKind::Latex) {
            super::preview::latex::draw(app, frame, area);
        } else {
            super::preview::markdown::draw(app, frame, area);
        }
        return None;
    }
    // 分栏或窄窗口回退预览时保留预览图片的缓存。
    if app.shown_picture().is_none() {
        app.preview.picture_cache = None;
    }
    if app.editor.documents[index].diff.is_some() {
        diff::draw_diff(app, frame, index);
        return None;
    }
    if app.editor.documents[index].panel_ref::<LogView>().is_some() {
        let id = app.editor.documents[index].id;
        super::git::log::draw_log(app, frame, id);
        return None;
    }
    if app.combined_active() {
        diff::combined::draw_combined(app, frame, index);
        return None;
    }
    if app.editor.documents[index].hex.is_some() {
        hex::draw_hex(app, frame, index);
        return None;
    }
    // 文件仍在读取（仅读取耗时较长时执行到此处）：提示正在读取的文件名和读了多少。
    if app.editor.documents[index].is_pending() {
        let name = app.editor.documents[index].name().into_owned();
        match app.reading_bar(app.editor.documents[index].id) {
            Some(fraction) => draw_reading(app, frame, &name, fraction),
            None => draw_placeholder(app, frame, t!("editor-reading", name = name), &[]),
        }
        return None;
    }
    if let Some(reason) = app.editor.documents[index].unsupported.clone() {
        use PlaceholderAction::*;
        let actions: &[(PlaceholderAction, &str)] = match reason {
            Unsupported::Media(_)
                if app.editor.documents[index]
                    .path
                    .as_deref()
                    .is_some_and(inlay_backend::is_remote) =>
            {
                &[(Download, t!("menu-download"))]
            }
            Unsupported::Media(_) => &[
                (OpenWithDefaultApp, t!("common-open-with-default-app")),
                (Reveal, system::reveal_label()),
            ],
            Unsupported::Binary(_) => &[
                (ShowHex, t!("editor-show-hex")),
                (OpenAsText, t!("editor-open-anyway")),
                (OpenWithDefaultApp, t!("common-open-with-default-app")),
                (Reveal, system::reveal_label()),
            ],
            Unsupported::TooLarge(_) => &[
                (ShowHex, t!("editor-show-hex")),
                (OpenWithDefaultApp, t!("common-open-with-default-app")),
                (Reveal, system::reveal_label()),
            ],
            Unsupported::Unreadable(_)
            | Unsupported::Image
            | Unsupported::Workbook
            | Unsupported::Docx
            | Unsupported::Epub
            | Unsupported::Pdf => &[
                (Retry, t!("editor-retry")),
                (Reveal, system::reveal_label()),
            ],
        };
        let message = if let Unsupported::Media(size) = reason {
            let format = app.editor.documents[index]
                .path
                .as_deref()
                .and_then(inlay_preview::media::format_label)
                .unwrap_or("");
            format!("{reason} · {format} · {}", inlay_editor::size_text(size))
        } else {
            reason.to_string()
        };
        draw_placeholder(app, frame, message, actions);
        return None;
    }

    Some(index)
}

#[cfg(test)]
mod tests;
