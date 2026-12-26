//! 保留最近的失败摘要，用户选定并确认后才把 Markdown 发到剪贴板。
use super::*;
use crate::app::Focus;
use std::fmt::Write;
use std::path::Path;

#[derive(Clone)]
pub(in crate::app) struct Failure {
    cwd: PathBuf,
    command: String,
    code: i32,
    elapsed: Option<u32>,
    secrets: Vec<String>,
    report: String,
}

// 先处理完整日志的多行密钥，再截取尾部。否则头部标记可能已被裁掉。
fn hide_key_blocks(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains("PRIVATE KEY-----") {
        return text.into();
    }
    let mut visible = String::new();
    let mut private = false;
    for line in text.lines() {
        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            private = true;
            visible.push_str("[…]\n");
        } else if line.contains("-----END ") && line.contains("PRIVATE KEY-----") {
            if !private {
                // 历史记录可能从密钥中段开始。
                visible.clear();
                visible.push_str("[…]\n");
            }
            private = false;
        } else if !private {
            visible.push_str(line);
            visible.push('\n');
        }
    }
    visible.into()
}

fn sanitize(text: &str, secrets: &[String]) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if secrets.iter().any(|value| text.contains(value)) {
        return "[…]".to_owned();
    }
    let lower = text.to_ascii_lowercase();
    if [
        "authorization:",
        "proxy-authorization:",
        "authorization=",
        "access_token",
        "api-key:",
        "--api-key",
        "--secret",
        "cookie:",
        "password:",
        "token:",
        "bearer ",
        "password=",
        "secret=",
        "token=",
        "api_key=",
        "--password",
        "--token",
        "ghp_",
        "github_pat_",
        "private key",
    ]
    .iter()
    .any(|key| lower.contains(key))
    {
        return "[…]".into();
    }
    // 带用户名/密码的 URL 不进入剪贴板。
    if text.split("://").skip(1).any(|tail| {
        tail.split(['/', '?', '#', ' '])
            .next()
            .is_some_and(|authority| authority.contains('@'))
    }) {
        return "[…]".to_owned();
    }
    text
}

impl Failure {
    pub(in crate::app) fn new(
        cwd: &Path,
        command: &str,
        code: i32,
        elapsed: Option<u32>,
        env: &[(String, String)],
    ) -> Self {
        let mut secrets = env
            .iter()
            .flat_map(|(_, value)| value.split(['\r', '\n']))
            .map(|line| line.chars().filter(|c| !c.is_control()).collect::<String>())
            .filter(|value| !value.is_empty())
            .take(129)
            .collect::<Vec<_>>();
        // 限制每行的匹配次数。配置过多时整段隐去，不能只检查前面的值。
        if secrets.len() > 128 {
            secrets = vec![String::new()];
        }
        let command = sanitize(command, &secrets).chars().take(1500).collect();
        Self {
            cwd: cwd.to_owned(),
            command,
            code,
            elapsed,
            secrets,
            report: String::new(),
        }
    }
}

impl App {
    pub(in crate::app) fn remember_failure(
        &mut self,
        mut failure: Failure,
        output: &str,
        issues: &[Problem],
        truncated: bool,
    ) {
        let mut body = format!("## {}\n\n", t!("checks-report"));
        let dir = self
            .relative_path(&failure.cwd)
            .unwrap_or_else(|| inlay_editor::display_path(&failure.cwd, None));
        let dir = if dir.is_empty() { "." } else { &dir };
        let _ = writeln!(body, "- cwd  {}", sanitize(dir, &failure.secrets));
        let _ = writeln!(body, "- {}  {}", t!("checks-exit"), failure.code);
        if let Some(ms) = failure.elapsed {
            let _ = writeln!(body, "- {ms} ms");
        }
        let _ = writeln!(body, "\n    $ {}\n", failure.command);
        let output = hide_key_blocks(output);
        // 诊断由原日志派生，不能绕过上面的区块过滤。
        let issues = if matches!(&output, std::borrow::Cow::Owned(_)) {
            &[][..]
        } else {
            issues
        };
        for p in issues.iter().take(8) {
            let path = self
                .relative_path(&p.path)
                .unwrap_or_else(|| inlay_editor::display_path(&p.path, None));
            let location = format!(
                "{}:{}:{}  {}",
                path,
                p.position.line.saturating_add(1),
                p.position.character.saturating_add(1),
                p.message
            );
            let _ = writeln!(
                body,
                "- {}",
                sanitize(&location, &failure.secrets)
                    .chars()
                    .take(320)
                    .collect::<String>()
            );
        }
        let mut lines = Vec::new();
        let mut left = 8192;
        let mut clipped = truncated || issues.len() > 8;
        for line in output.lines().rev().filter(|l| !l.trim().is_empty()) {
            if lines.len() >= 48 || left == 0 {
                clipped = true;
                break;
            }
            let safe = sanitize(line, &failure.secrets);
            let excerpt: String = safe.chars().take(left.min(640)).collect();
            clipped |= excerpt.len() < safe.len();
            left -= excerpt.chars().count();
            lines.push(excerpt);
        }
        if clipped {
            let _ = writeln!(body, "\n_{}_", t!("checks-clipped"));
        }
        body.push('\n');
        for line in lines.into_iter().rev() {
            let _ = writeln!(body, "    {line}");
        }
        failure.secrets.clear();
        failure.report = body;
        self.checks.failures.push_front(failure);
        self.checks.failures.truncate(12);
    }

    pub(in crate::app) fn choose_failure_report(&mut self) {
        if self.checks.failures.is_empty() {
            self.flash(t!("checks-no-report"));
            return;
        }
        let entries = self.checks.failures.clone();
        let titles = entries
            .iter()
            .map(|entry| {
                format!(
                    "× {}  {} · {}",
                    entry.code,
                    entry.command,
                    inlay_editor::display_name(&entry.cwd)
                )
            })
            .collect();
        if entries.len() == 1 {
            self.failure_actions(entries[0].report.clone());
            return;
        }
        self.choose_titles(titles, move |app, i| {
            app.failure_actions(entries[i].report.clone())
        });
    }

    fn failure_actions(&mut self, report: String) {
        use crate::app::input::context_menu::MenuLabel;
        let preview = MenuLabel {
            title: t!("checks-preview").to_owned(),
            subtitle: Some(t!("checks-report-title").to_owned()),
            tooltip: Some(report.clone()),
        };
        let copy = MenuLabel::plain(t!("checks-copy"));
        self.show_choices(
            vec![
                (preview, None),
                (copy, None),
                (MenuLabel::plain(t!("common-cancel")), None),
            ],
            move |app, i| match i {
                0 => {
                    app.editor.show_output(t!("checks-report-title"), &report);
                    app.focus = Focus::Editor;
                    app.relayout();
                    app.ensure_caret_visible();
                    app.request_redraw();
                }
                1 => {
                    app.set_clipboard(report.clone(), false);
                    app.flash(t!("checks-report-copied"));
                }
                _ => {}
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_report_hides_multiline_values_and_pem_body_before_excerpting() {
        let mut app = App::for_test(Default::default(), Default::default());
        let f = Failure::new(
            Path::new("project"),
            "deploy",
            1,
            None,
            &[("VAR".into(), "alpha-value\r\nbeta-value".into())],
        );
        assert_eq!(
            sanitize("see https://host and https://dev:secret@host/a", &[]),
            "[…]"
        );
        let output = format!(
            "alpha-value\nbeta-value\n-----BEGIN OPENSSH PRIVATE KEY-----\n{}-----END OPENSSH PRIVATE KEY-----\nnormal failure\n",
            "sensitive-line\n".repeat(90)
        );
        app.remember_failure(f, &output, &[], false);
        let report = &app.checks.failures[0].report;
        assert!(!report.contains("sensitive-line") && report.contains("normal failure"));
        let f = Failure::new(
            Path::new("project"),
            "deploy",
            1,
            None,
            &[("VAR".into(), "alpha-value\r\nbeta-value".into())],
        );
        app.remember_failure(f, "alpha-value\nbeta-value\nother", &[], false);
        let report = &app.checks.failures[0].report;
        assert!(!report.contains("alpha-value") && !report.contains("beta-value"));
    }

    #[test]
    fn failure_report_limits_output_and_excludes_environment_values() {
        let mut app = App::for_test(Default::default(), Default::default());
        let f = Failure::new(
            Path::new("project"),
            "cargo test",
            101,
            Some(96),
            &[("KEY".into(), "some-secret".into())],
        );
        let p = issue(
            PathBuf::from("src/lib.rs"),
            9,
            3,
            "missing".into(),
            Severity::Error,
        );
        let output = format!(
            "{}\nAuthorization: abc\nsome-secret\npanic!",
            "noisy\n".repeat(1000)
        );
        app.remember_failure(f, &output, &[p], false);
        let report = &app.checks.failures[0].report;
        assert!(
            report.contains("cargo test")
                && report.contains("101")
                && report.contains("lib.rs:10:4")
                && report.contains("panic!")
        );
        assert!(!report.contains("some-secret") && !report.contains("abc") && report.len() < 2048);
        assert!(app.checks.failures[0].secrets.is_empty());
    }
}
