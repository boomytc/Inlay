//! 提交视图中的增删行数：读完状态之后在后台另行统计，统计期间沿用上一次的结果。
//!
//! 统计要比较每个改动文件的内容，比读状态慢得多；分开进行使文件列表随状态立即更新，行数稍后
//! 补上。同一时刻只进行一次统计，新的状态到来时放弃尚未完成的那次。

use super::*;

pub(super) struct Counted {
    cache: inlay_git::UntrackedLines,
    counts: inlay_git::LineCounts,
}

impl App {
    /// 是否统计并显示增删行数（`git.lineCounts`，默认为是）。
    pub(crate) fn git_line_counts_shown(&self) -> bool {
        self.config.git_line_counts != Some(false)
    }

    /// 在后台统计当前仓库状态中各文件的增删行数，完成后由 [`Self::git_take_line_counts`] 采用。
    ///
    /// 提交视图不在侧栏中时不统计，切换到提交视图时再统计（见 [`App::set_sidebar_view`]）。
    pub(in crate::app) fn git_count_lines(&mut self) {
        self.git.line_counts_running = None;
        let shown = self.panels.sidebar.view == crate::layout::SidebarView::Commit;
        if !self.git_line_counts_shown() || !shown {
            return;
        }
        let (Some(root), Some(status)) = (self.git.root.clone(), self.git.status.as_ref()) else {
            return;
        };
        // 统计只用到条目和 `HEAD`，不复制忽略列表等其余部分。
        let status = Status {
            oid: status.oid.clone(),
            entries: status.entries.clone(),
            ..Status::default()
        };
        let Some(job) = self.git_job() else {
            return;
        };
        let (cancel, sender) = GitTask::start(&mut self.git.line_counts_running, job);
        let mut cache = std::mem::take(&mut self.git.untracked_lines);
        self.spawn_git(UserEvent::GitStatus, move |tool| {
            let result = tool.ok().filter(|_| !cancel.is_cancelled()).map(|git| {
                let counts = git.line_counts(&root, &status, &mut cache, &cancel);
                Counted { cache, counts }
            });
            let _ = sender.send(result);
        });
    }

    /// 只接受仍有效的这次统计，工具不可用时也要释放任务。
    pub(super) fn git_take_line_counts(&mut self) {
        let Some(Counted { cache, counts }) =
            GitTask::take(&mut self.git.line_counts_running).flatten()
        else {
            return;
        };
        self.git.untracked_lines = cache;
        if let Some(status) = &mut self.git.status
            && status.line_counts != counts
        {
            status.line_counts = counts;
            self.request_redraw();
        }
    }

    /// 打开或关闭 `git.lineCounts` 之后：打开时统计当前仓库和列出的其他仓库，关闭时停止统计。
    pub(in crate::app) fn apply_git_line_counts(&mut self) {
        self.git_count_lines();
        if !self.git_line_counts_shown() {
            self.git.untracked_lines = Default::default();
            self.git.other_lines = Default::default();
        }
        if self.commit_shows_others() {
            self.git_read_summaries();
        }
        self.request_redraw();
    }
}
