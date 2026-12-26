//! 编译输出按工作目录和命令更新，保留其他运行配置的结果。命令块可能早于画面到达。
use super::{App, Request, helper, locate::locations};
use crate::app::checks::failures::Failure;
use crate::app::{checks::issue, lsp::commands::Problem};
use inlay_lsp::Severity;
use inlay_pty::protocol::{Block, Line};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub(super) struct Report {
    pub(super) tab: u16,
    block: u32,
    cwd: PathBuf,
    folder: PathBuf,
    name: String,
    failed: bool,
    failure: Option<Failure>,
    elapsed: Option<u32>,
    output: String,
    truncated: bool,
    line_limit: bool,
    tests: Option<std::sync::Arc<crate::app::checks::tests_view::Batch>>,
}

impl App {
    pub(super) fn collect_finished_commands(&mut self, id: u16, blocks: &[Block]) {
        let Some(tab) = self.terminal.by_id(id) else {
            return;
        };
        if let Some(run) = &mut tab.shell_run {
            run.observe(blocks);
        }
        let old = tab.early_blocks.as_ref().unwrap_or(&tab.blocks);
        let finished = newly_finished(old, blocks);
        for block in finished {
            self.collect_command(id, block);
        }
    }

    fn collect_command(&mut self, id: u16, block: &Block) {
        let Some(tab) = self.terminal.by_id(id) else {
            return;
        };
        let configured = tab.run.as_ref().or_else(|| {
            tab.shell_run
                .as_ref()
                .filter(|r| r.block == Some(block.id))
                .map(|r| &r.entry)
        });
        let name = configured
            .map(|e| e.config.name.clone())
            .unwrap_or_else(|| block.text.trim().to_owned());
        if name.is_empty() {
            return;
        }
        let tests = configured.and_then(|e| e.tests.clone());
        let root = self.editor.root();
        let cwd = if block.cwd.is_empty() || tab.run.is_some() {
            if tab.cwd.is_empty() {
                root.map(Path::to_owned)
            } else {
                Some(helper::bytes_path(&tab.cwd))
            }
        } else {
            helper::reported_path(root, super::blocks::path_from_bytes(&block.cwd))
        };
        let Some(cwd) = cwd else { return };
        let folder = configured.map_or_else(|| cwd.clone(), |e| e.folder.clone());
        let failed = block.exit != Some(0);
        let capture = configured.is_some() || failed;
        let failure = block.exit.filter(|code| *code != 0).map(|code| {
            let command = configured.map_or_else(
                || name.clone(),
                |entry| entry.report_command(self.config.terminal_shell.as_deref()),
            );
            Failure::new(
                &cwd,
                &command,
                code,
                block.duration,
                configured
                    .map(|r| r.config.env.as_slice())
                    .unwrap_or_default(),
            )
        });
        let t = &mut self.terminal;
        if let Some(i) = t
            .reports
            .iter()
            .position(|r| r.folder == folder && r.name == name)
        {
            let r = t.reports.swap_remove(i);
            t.requests.retain(|&(_, tab, purpose)| {
                tab != r.tab || purpose != Request::Diagnostics(r.block)
            });
        }
        if !capture || block.output >= block.end || block.output.is_none() {
            if let Some(batch) = tests {
                self.checks
                    .suite
                    .record(&batch, "", block.duration, failed, false);
            }
            if let Some(failure) = failure {
                self.remember_failure(failure, "", &[], false);
            }
            self.checks.build_finished(folder, name, Vec::new());
            self.request_redraw();
            return;
        }
        if t.client.is_none() {
            return;
        }
        // 仅保留有限的命令块，超量输出仍可在原终端中查看。
        if t.reports.len() >= 32 {
            return;
        }
        let start = block.output.unwrap_or_default();
        let end = block.end.unwrap_or(start).min(start.saturating_add(20000));
        t.reports.push(Report {
            tab: id,
            block: block.id,
            cwd,
            folder,
            name,
            failed,
            failure,
            elapsed: block.duration,
            output: String::new(),
            truncated: false,
            line_limit: block.end.is_some_and(|last| last > end),
            tests,
        });
        t.request(id, (start, end), Request::Diagnostics(block.id));
    }

    pub(super) fn collect_command_lines(
        &mut self,
        id: u16,
        block: u32,
        lines: Vec<Line>,
        done: bool,
    ) {
        let t = &mut self.terminal;
        let Some(i) = t
            .reports
            .iter()
            .position(|r| r.tab == id && r.block == block)
        else {
            return;
        };
        let report = &mut t.reports[i];
        if !report.truncated {
            report.truncated = append_lines(&mut report.output, lines, 2 << 20);
        }
        if !done {
            return;
        }
        let report = t.reports.swap_remove(i);
        if let Some(batch) = report.tests {
            self.checks.suite.record(
                &batch,
                &report.output,
                report.elapsed,
                report.failed,
                report.truncated || report.line_limit,
            );
        }
        let issues = parse(&report.cwd, &report.output, report.failed);
        if let Some(failure) = report.failure {
            self.remember_failure(
                failure,
                &report.output,
                &issues,
                report.truncated || report.line_limit,
            );
        }
        self.checks
            .build_finished(report.folder, report.name, issues);
        self.request_redraw();
    }
}

/// 一次帧更新可能包含多条命令。按结束顺序处理，同一命令最后一次的结果优先。
fn newly_finished<'a>(old: &[Block], blocks: &'a [Block]) -> Vec<&'a Block> {
    let mut result = Vec::new();
    for block in blocks
        .iter()
        .rev()
        .filter(|b| b.end.is_some() && b.exit.is_some())
    {
        if old
            .iter()
            .rev()
            .any(|b| b.id == block.id && b.end.is_some() && b.exit == block.exit)
        {
            break;
        }
        result.push(block);
        if result.len() >= 32 {
            break;
        }
    }
    result.reverse();
    result
}

/// 只解析连续且完整的行。截断后不能把下一批历史拼到上一行末尾。
fn append_lines(out: &mut String, lines: Vec<Line>, limit: usize) -> bool {
    for line in lines {
        if out.len() + line.text.len() + usize::from(!line.wrapped) > limit {
            out.truncate(out.rfind('\n').map_or(0, |i| i + 1));
            return true;
        }
        out.push_str(&line.text);
        if !line.wrapped {
            out.push('\n');
        }
    }
    false
}

fn parse(cwd: &Path, output: &str, failed: bool) -> Vec<Problem> {
    let mut seen = HashSet::new();
    let mut issues = Vec::new();
    let mut headline = None;
    for text in output
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() < 8192)
    {
        let lower = text.to_lowercase();
        let warning = lower.starts_with("warning") || lower.contains(": warning");
        if lower.starts_with("error")
            || lower.starts_with("warning")
            || lower.starts_with("thread ")
        {
            headline = Some((text, warning));
        }
        if !text.contains([':', ',']) {
            continue;
        }
        let line = Line {
            text: text.to_owned(),
            ..Default::default()
        };
        for loc in locations(&line, false) {
            let Some(n) = loc.line else { continue };
            let Some(path) = helper::reported_path(Some(cwd), PathBuf::from(&loc.path)) else {
                continue;
            };
            let path = cwd.join(path);
            let (title, warn) = if text.starts_with("-->") || text.starts_with(":::") {
                headline.unwrap_or((text, warning))
            } else {
                (text, warning)
            };
            if !failed && !warn {
                continue;
            }
            if !seen.insert((path.clone(), n, loc.col)) {
                continue;
            }
            let severity = if warn {
                Severity::Warning
            } else {
                Severity::Error
            };
            issues.push(issue(
                path,
                n.saturating_sub(1),
                loc.col.unwrap_or(1).saturating_sub(1),
                title.to_owned(),
                severity,
            ));
            if issues.len() >= 2000 {
                return issues;
            }
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finished_commands_in_the_same_frame_keep_earlier_failures() {
        let blocks = [0, 1, 2].map(|id| Block {
            id,
            end: Some(4),
            exit: Some(i32::from(id == 1)),
            ..Default::default()
        });
        assert_eq!(
            newly_finished(&blocks[..1], &blocks),
            [&blocks[1], &blocks[2]]
        );
        assert!(newly_finished(&blocks, &blocks).is_empty());
    }

    #[test]
    fn diagnostics_truncation_drops_incomplete_wrapped_lines() {
        let mut out = String::from("ok\nerror: src/");
        let line = Line {
            text: "main.rs:10".into(),
            ..Default::default()
        };
        assert!(append_lines(&mut out, vec![line], 18));
        assert_eq!(out, "ok\n");
    }

    #[test]
    fn mixed_compiler_diagnostics_use_command_directory() {
        let root = std::env::temp_dir();
        let output = "warning: unused variable\n   --> src/lib.rs:4:7\npath/ui.ts(8,3): error TS23: missing\n";
        let issues = parse(&root, output, true);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].path, root.join("src/lib.rs"));
        assert_eq!(issues[0].severity, Severity::Warning);
        assert_eq!(issues[0].position.line, 3);
        assert_eq!(issues[1].position.character, 2);
        assert_eq!(parse(&root, output, false).len(), 1);
    }
}
