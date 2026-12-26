//! 窗口底部共用的问题和测试列表。只绘制可见行，筛选不会改变数据源。
use super::{App, PromptKind, lsp::commands::Problem};
use crate::field::TextField;
use cpui_render::Rect;
use inlay_i18n::t;
use inlay_lsp::{Position, PositionEncoding, Severity};
use std::path::PathBuf;

pub(in crate::app) mod failures;
pub(crate) mod tests_view;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    Lsp,
    Terminal,
    Markdown,
    Latex,
}
impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Lsp => "LSP",
            Self::Terminal => t!("checks-build"),
            Self::Markdown => "Markdown",
            Self::Latex => "LaTeX",
        }
    }
}
pub(in crate::app) fn issue(
    path: PathBuf,
    line: usize,
    col: usize,
    message: String,
    severity: Severity,
) -> Problem {
    Problem {
        path,
        position: Position {
            line,
            character: col,
        },
        offset: None,
        revision: None,
        encoding: PositionEncoding::Utf32,
        message,
        severity,
    }
}

#[derive(Default)]
pub(crate) struct Panel {
    pub open: bool,
    pub tests: bool,
    pub area: Rect,
    pub hits: Vec<(Rect, Target)>,
    pub dirty: bool,
    pub scroll: f32,
    pub selected: Option<usize>,
    pub filters: [String; 2],
    pub severity: Option<Severity>,
    pub source: Option<Source>,
    pub rows: Vec<Row>,
    pub(in crate::app) markdown: Vec<Problem>,
    pub(in crate::app) builds: std::collections::VecDeque<(PathBuf, String, Vec<Problem>)>,
    pub(crate) suite: tests_view::Suite,
    pub(in crate::app) failures: std::collections::VecDeque<failures::Failure>,
}

pub(crate) struct Row {
    pub source: Source,
    pub path: String,
    pub title: String,
    pub severity: Severity,
    pub test: Option<usize>,
    problem: Problem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Problems,
    Tests,
    Close,
    Filter,
    Severity,
    Source,
    Prev,
    Next,
    Row(usize),
    Run(usize),
    Refresh,
    Failures,
    RerunLast,
    FailureReport,
    Module,
    All,
}

pub(crate) const HEADER: f32 = 35.;
pub(crate) const ROW: f32 = 26.;

impl Panel {
    pub(in crate::app) fn folder_list_changed(&mut self) {
        // 目录改变取消后续步骤，但正在运行的终端仍需等本次退出。
        self.suite.clear_discovery();
        self.rows.clear();
        self.hits.clear();
        self.markdown.clear();
        self.builds.clear();
        self.failures.clear();
        self.dirty = true;
    }
    pub(crate) fn has_failure_reports(&self) -> bool {
        !self.failures.is_empty()
    }
    pub fn filter(&self) -> &str {
        &self.filters[self.tests as usize]
    }
    pub fn limit(&self) -> f32 {
        (self.rows.len() as f32 * ROW - (self.area.h - HEADER)).max(0.)
    }
    pub(in crate::app) fn build_finished(
        &mut self,
        folder: PathBuf,
        name: String,
        issues: Vec<Problem>,
    ) {
        self.builds
            .retain(|(dir, task, _)| dir != &folder || task != &name);
        if !issues.is_empty() {
            self.builds.push_front((folder, name, issues));
            self.builds.truncate(32);
        }
        self.dirty = true;
    }
}

impl App {
    pub(in crate::app) fn place_checks(&mut self) {
        self.checks.area = Rect::default();
        if !self.checks.open || self.git.panel.full && self.git_panel_shown() {
            return;
        }
        let l = &mut self.layout;
        if l.editor.h < 112. {
            return;
        }
        let h = (l.editor.h * 0.34).round().clamp(64., 270.);
        self.checks.area = Rect::new(l.editor.x, l.editor.bottom() - h, l.editor.w, h);
        for rect in [&mut l.editor, &mut l.gutter, &mut l.text] {
            rect.h = (rect.h - h - crate::theme::ISLAND_GAP).max(0.);
        }
    }

    pub(in crate::app) fn toggle_checks(&mut self, tests: bool) {
        if tests && !self.terminal_enabled() {
            return;
        }
        let open = !self.checks.open || self.checks.tests != tests;
        self.checks.open = open;
        self.checks.tests = tests;
        if !open || !tests {
            self.checks.suite.cancel_scan();
        }
        self.reset_checks_filter_position();
        if open && tests {
            self.discover_tests(None);
        }
        if !open {
            self.checks.rows.clear();
            self.checks.hits.clear();
        }
        self.relayout();
        self.request_redraw();
    }

    pub(crate) fn refresh_checks(&mut self) {
        if self.checks.open && self.checks.tests {
            self.refresh_test_inputs();
        }
        if !self.checks.open || !self.checks.dirty {
            return;
        }
        let panel = &self.checks;
        let query = panel.filter().to_lowercase();
        let mut rows = Vec::new();
        let mut add = |source: Source, problem: Problem, test: Option<usize>| {
            let severity = problem.severity;
            if test.is_none()
                && (panel.source.is_some_and(|s| s != source)
                    || panel.severity.is_some_and(|s| s != severity))
            {
                return;
            }
            let path = self
                .relative_path(&problem.path)
                .unwrap_or_else(|| inlay_editor::display_path(&problem.path, None));
            if !query.is_empty()
                && !path.to_lowercase().contains(&query)
                && !problem.message.to_lowercase().contains(&query)
            {
                return;
            }
            let title = problem
                .message
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned();
            let path = format!(
                "{}:{}:{}",
                path,
                problem.position.line.saturating_add(1),
                problem.position.character.saturating_add(1)
            );
            rows.push(Row {
                source,
                path,
                title,
                severity,
                problem,
                test,
            });
        };
        if panel.tests {
            for (i, case) in panel.suite.cases.iter().enumerate() {
                add(Source::Terminal, case.issue(&panel.suite), Some(i));
            }
        } else {
            for p in self.collect_lsp_problems() {
                add(Source::Lsp, p, None);
            }
            for p in self.collect_latex_problems() {
                add(Source::Latex, p, None);
            }
            for p in &panel.markdown {
                add(Source::Markdown, p.clone(), None);
            }
            for (_, _, list) in &panel.builds {
                for p in list {
                    add(Source::Terminal, p.clone(), None);
                }
            }
            rows.sort_by(|a, b| {
                (&a.problem.path, a.problem.position, a.severity).cmp(&(
                    &b.problem.path,
                    b.problem.position,
                    b.severity,
                ))
            });
        }
        let p = &mut self.checks;
        p.selected = p.selected.and_then(|i| p.rows.get(i)).and_then(|s| {
            rows.iter()
                .position(|r| r.path == s.path && r.source == s.source && r.title == s.title)
        });
        p.rows = rows;
        p.dirty = false;
        p.scroll = p.scroll.min(p.limit());
    }

    fn reset_checks_filter_position(&mut self) {
        self.checks.dirty = true;
        self.checks.selected = None;
        self.checks.scroll = 0.;
        self.request_redraw();
    }
    pub(in crate::app) fn filter_checks(&mut self, value: String) {
        self.checks.filters[self.checks.tests as usize] = value.trim().to_owned();
        self.reset_checks_filter_position();
    }

    pub(in crate::app) fn scroll_checks(&mut self, dy: f32) {
        self.checks.scroll = (self.checks.scroll + dy).clamp(0., self.checks.limit());
        self.request_redraw();
    }
    fn visit_check(&mut self, i: usize) {
        let Some(row) = self.checks.rows.get(i) else {
            return;
        };
        let problem = row.problem.clone();
        let p = &mut self.checks;
        p.selected = Some(i);
        let y = i as f32 * ROW;
        p.scroll = p.scroll.max(y + ROW + HEADER - p.area.h).min(y);
        self.goto_diagnostic(problem);
        self.request_redraw();
    }
    pub(in crate::app) fn step_check(&mut self, forward: bool) {
        if !self.checks.open || self.checks.tests {
            self.toggle_checks(false);
        }
        self.refresh_checks();
        let n = self.checks.rows.len();
        if n == 0 {
            self.flash(t!("checks-empty"));
            return;
        }
        let i = match self.checks.selected {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if forward => 0,
            None => n - 1,
        };
        self.visit_check(i);
    }

    pub(in crate::app) fn click_check(&mut self, x: f32, y: f32) {
        let Some((_, hit)) = self
            .checks
            .hits
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .copied()
        else {
            return;
        };
        use Target::*;
        match hit {
            Close => self.toggle_checks(self.checks.tests),
            Problems | Tests => {
                if self.checks.tests != (hit == Tests) {
                    self.toggle_checks(hit == Tests);
                }
            }
            Filter => {
                let mut field = TextField::default();
                field.set_text(self.checks.filter());
                field.select_all();
                self.open_prompt(PromptKind::CheckFilter, field);
            }
            Source => {
                let options = [
                    None,
                    Some(self::Source::Lsp),
                    Some(self::Source::Terminal),
                    Some(self::Source::Markdown),
                    Some(self::Source::Latex),
                ];
                self.choose_titles(
                    options
                        .iter()
                        .map(|s| s.map_or(t!("checks-source"), self::Source::name).to_owned())
                        .collect(),
                    move |app, i| {
                        app.checks.source = options[i];
                        app.reset_checks_filter_position();
                    },
                );
            }
            Severity => {
                use inlay_lsp::Severity as S;
                let options = [
                    None,
                    Some(S::Error),
                    Some(S::Warning),
                    Some(S::Information),
                    Some(S::Hint),
                ];
                self.choose_titles(
                    options
                        .iter()
                        .map(|s| {
                            s.map_or(t!("checks-level"), super::lsp::diagnostic_label)
                                .to_owned()
                        })
                        .collect(),
                    move |app, i| {
                        app.checks.severity = options[i];
                        app.reset_checks_filter_position();
                    },
                );
            }
            Prev | Next => self.step_check(hit == Next),
            Row(i) => self.visit_check(i),
            Run(i) => self.run_test_ids(vec![i]),
            Refresh => self.discover_tests(None),
            Failures => self.rerun_failed_tests(),
            RerunLast => self.rerun_last_tests(),
            FailureReport => self.choose_failure_report(),
            Module => self.select_test_module(),
            All => self.run_test_ids(self.checks.rows.iter().filter_map(|r| r.test).collect()),
        }
    }
}
