//! 提交视图顶部的绘制：工具按钮、多仓库按需切换条、说明条和撤销条。

use super::*;

/// 绘制第二行右端的五个按钮（左边是共用的项目栏）：「树形/列表切换」「全部折叠」「日志」
/// 「刷新」「⋯」。
///
/// 按钮都只有图标，做什么写在悬停提示里。
/// 读取期间「刷新」的图标旋转，至少转满一圈（见 `App::commit_refreshing`）。「⋯」的下拉菜单
/// 里有同步、储藏、远程仓库和显示方式。
pub(super) fn draw_header(
    app: &mut App,
    frame: &mut Frame<'_>,
    parts: &CommitParts,
    hits: &mut Vec<(Rect, CommitTarget)>,
) {
    let header = parts.header;
    let p = &*app.palette;
    for (rect, target) in parts.tools {
        let open = target == CommitTarget::More
            && app.overlays.menu_button == Some(crate::app::MenuButton::CommitMore);
        let hovered = app.pointer.hover == Hover::Commit(target);
        draw_button(frame, p, rect, header, hovered, open);
        let color = if hovered || open {
            p.text
        } else {
            p.text_muted
        };
        let c = center(rect);
        match target {
            CommitTarget::ToggleLayout if app.git.commit.flat() => {
                icons::tree_view(frame, c, color, header);
            }
            CommitTarget::ToggleLayout => icons::list_view(frame, c, color, header),
            CommitTarget::Log => icons::history(frame, c, color, header),
            CommitTarget::Refresh if app.commit_refreshing() => {
                icons::refresh_turned(frame, c, icons::spin_turn(), color, header);
            }
            CommitTarget::Refresh => icons::refresh(frame, c, color, header),
            CommitTarget::CollapseAll => icons::collapse_all(frame, c, color, header),
            _ => icons::more(frame, c, color, header),
        }
        hits.push((rect, target));
    }
}

/// 绘制多仓库场景下按需出现的仓库切换条；单仓库或开启「显示全部仓库」时不绘制。
pub(super) fn draw_context(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &CommitParts,
    hits: &mut Vec<(Rect, CommitTarget)>,
) {
    let Some(row) = parts.location else {
        return;
    };
    let p = &*app.palette;
    let clip = app.layout.sidebar;
    let name = app.git_current_repository_name();
    let size = app.fonts.ui_small;
    let (icon_at, room_left) = LOCATION_LEAD;
    let room = (row.w - room_left - CONTEXT_PICK_TAIL).max(0.0);
    let full = frame.measure(Font::ui(size), &name);
    let pick = Rect::new(
        row.x,
        row.y,
        room_left + full.min(room) + CONTEXT_PICK_TAIL,
        row.h,
    );
    let open = app.picker_lists_repositories();
    let hovered = app.pointer.hover == Hover::Commit(CommitTarget::Location);
    draw_button(frame, p, pick, clip, hovered, open);
    hits.push((pick, CommitTarget::Location));
    let lit = hovered || open;
    let cy = icon_center_y(app, row, size);
    let ink = if lit { p.text } else { p.text_muted };
    icons::folder_small(frame, (pick.x + icon_at, cy), ink, clip);
    let shown = fit(frame, &name, size, room, false);
    let x = label(
        frame,
        app,
        size,
        (pick.x + room_left, row),
        &shown,
        ink,
        clip,
    );
    icons::chevron(frame, (x + 9.0, cy), 5.5, Direction::Down, p.text_dim, clip);
}

/// 「上一次提交」一栏中提交信息离行左边的距离（逻辑像素）：前面是 13 宽的提交记号，左右各留 2
/// 和 6。
const LAST_COMMIT_TEXT: f32 = 21.0;

/// 绘制合并、变基等暂停时提交信息上方的说明条。
///
/// 说明条显示进行中的操作和仍有冲突的文件数，右端为「中止」。仍有冲突时底色和图标使用冲突色；
/// 冲突全部解决后改用淡强调色，提示用户可以提交。
pub(super) fn draw_banner(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &CommitParts,
    hits: &mut Vec<(Rect, CommitTarget)>,
) {
    let (Some((rect, abort)), Some(status)) = (parts.banner, app.git.status.as_ref()) else {
        return;
    };
    let Some(operation) = status.operation else {
        return;
    };
    let p = &*app.palette;
    let clip = app.layout.sidebar.intersect(rect);
    let unresolved = status.unresolved.len();
    let conflicted = status
        .entries
        .iter()
        .any(inlay_editor::git::Entry::conflicted);
    let tint = if unresolved > 0 {
        p.git_conflict
    } else {
        p.accent
    };
    frame.rounded(rect, RADIUS_ROW, tint.alpha(0.12));
    // 变基时写明进度：正在处理第几个提交，共几个。
    let op = match status.progress {
        Some((at, total)) => format!("{} {at}/{total}", operation.label()),
        None => operation.label().to_owned(),
    };
    let op = op.as_str();
    let text = match (unresolved, conflicted) {
        (0, true) => t!("git-operation-banner-resolved", operation = op),
        (0, false) => t!("git-operation-banner", operation = op),
        (n, _) => t!("git-operation-banner-conflicts", operation = op, count = n),
    };
    let size = app.fonts.ui_small;
    let mut x = rect.x + 8.0;
    if unresolved > 0 {
        icons::warning(frame, (x + 6.0, icon_center_y(app, rect, size)), tint, clip);
        x += 18.0;
    }
    let room = Rect::new(rect.x, rect.y, abort.x - 4.0 - rect.x, rect.h);
    ui_text_small(frame, app, x, rect, &text, p.text, clip.intersect(room));
    let hovered = app.pointer.hover == Hover::Commit(CommitTarget::Abort);
    draw_button(frame, p, abort, clip, hovered, false);
    let w = frame.measure(Font::ui(size), t!("git-operation-abort"));
    let color = if hovered { p.text } else { p.text_muted };
    let text_x = (abort.x + (abort.w - w) / 2.0).round();
    ui_text_small(
        frame,
        app,
        text_x,
        abort,
        t!("git-operation-abort"),
        color,
        clip,
    );
    hits.push((abort, CommitTarget::Abort));
}

/// 绘制「上一次提交」一栏：提交信息的第一行、提交时间，右端是「撤销」和「⋯」。
///
/// 位于视图的最底部，上沿有一条分隔线。
///
/// 只在上一次提交还没推送时出现（见 `App::commit_undoable`）；拉开、收起的途中按栏露出的高度
/// 裁掉。
pub(super) fn draw_undo(
    app: &App,
    frame: &mut Frame<'_>,
    parts: &CommitParts,
    hits: &mut Vec<(Rect, CommitTarget)>,
) {
    let (Some((bar, undo, more)), Some(last)) = (parts.undo, app.commit_undo_shown()) else {
        return;
    };
    // 收起途中（已经推送、撤销）不能再撤销，不响应点击。
    let mut leaving = Vec::new();
    let hits = if app.commit_undoable().is_some() {
        hits
    } else {
        &mut leaving
    };
    let p = &*app.palette;
    let clip = app.layout.sidebar.intersect(bar);
    frame.rect_clipped(Rect::new(bar.x, bar.y, bar.w, 1.0), 0.0, p.separator, clip);
    let left = parts.inner.x;
    let row = Rect::new(left, more.y, more.right() - left, more.h);
    let size = app.fonts.ui_small;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let time = display_local(&last.local, last.time, now);
    let time_w = frame.measure(Font::ui(size), &time);
    let time_x = (undo.x - 6.0 - time_w).max(row.x);
    ui_text_small(frame, app, time_x, row, &time, p.text_muted, clip);
    let room = Rect::new(row.x, row.y, (time_x - 8.0 - row.x).max(0.0), row.h);
    // 前面一个提交的记号：这一行写的是上一次提交，不是一条普通的说明。
    let mark = (row.x + 8.5, row.y + row.h / 2.0);
    icons::ref_icon(
        frame,
        icons::RefMark::Commit,
        mark,
        p.text_dim,
        clip.intersect(room),
    );
    let subject = fit(frame, &last.subject, size, room.w - LAST_COMMIT_TEXT, false);
    let subject_clip = clip.intersect(room);
    ui_text_small(
        frame,
        app,
        row.x + LAST_COMMIT_TEXT,
        row,
        &subject,
        p.text_muted,
        subject_clip,
    );

    // 「撤销」写成字：最常用的一项，放进菜单里看不出能撤销。平时用次要色，不比提交按钮显眼，
    // 悬停时才用强调色。
    let hovered = app.pointer.hover == Hover::Commit(CommitTarget::Undo);
    draw_button(frame, p, undo, clip, hovered, false);
    let text = t!("git-commit-undo");
    let w = frame.measure(Font::ui(size), text);
    let x = (undo.x + (undo.w - w) / 2.0).round();
    let ink = if hovered { p.accent } else { p.text_muted };
    ui_text_small(frame, app, x, undo, text, ink, clip);
    hits.push((undo, CommitTarget::Undo));

    let hovered = app.pointer.hover == Hover::Commit(CommitTarget::LastCommit);
    let open = app.overlays.menu_button == Some(crate::app::MenuButton::LastCommit);
    draw_button(frame, p, more, clip, hovered, open);
    let color = if hovered || open {
        p.text
    } else {
        p.text_muted
    };
    icons::more(frame, center(more), color, clip);
    hits.push((more, CommitTarget::LastCommit));
}
