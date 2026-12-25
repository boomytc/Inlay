//! 提交视图顶部的绘制：工具按钮、多仓库按需切换条、说明条。

use super::*;

/// 绘制第二行右端的五个按钮（左边是可折叠的更改标题）：「树形/列表切换」「审阅分支或全部折叠」「日志」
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
    let text = t!("git-commit-group-changes");
    let need = STASH_TITLE + frame.measure(Font::ui(app.fonts.ui_small), text) + 8.0;
    let skip = parts.tools[..2]
        .iter()
        .take_while(|(rect, target)| {
            rect.x - header.x - 12.0 < need
                || (app.git.commit.changes_closed && *target != CommitTarget::ReviewBranch)
        })
        .count();
    let title = Rect::new(
        header.x + 8.0,
        header.y,
        (parts.tools[skip].0.x - header.x - 12.0).max(0.0),
        header.h,
    );
    let target = CommitTarget::ChangesTitle;
    let closed = app.git.commit.changes_closed;
    draw_button(
        frame,
        p,
        title,
        header,
        app.pointer.hover == Hover::Commit(target),
        false,
    );
    icons::chevron_turned(
        frame,
        (title.x + ARROW, center(title).1),
        6.0,
        if closed { 0.0 } else { FRAC_PI_2 },
        p.text_dim,
        title,
    );
    ui_text_small(
        frame,
        app,
        title.x + STASH_TITLE,
        title,
        text,
        p.text,
        title,
    );
    hits.push((title, target));
    for (rect, target) in parts.tools.into_iter().skip(skip) {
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
            CommitTarget::ReviewBranch => icons::compare(frame, c, color, header),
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
    let conflicted = status.entries.iter().any(inlay_git::Entry::conflicted);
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
