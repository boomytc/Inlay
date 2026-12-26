//! 只读 GitHub 概览。每次打开固定仓库和提交，PR 的检查按该 PR 的提交查询。
use super::picker::{ForgeList, ForgeListKind, ForgeRow as Row, ForgeRowAction};
use crate::{
    app::App,
    credentials,
    web::{self, HttpRequest},
};
use inlay_config::Json;
use inlay_i18n::t;
use std::{path::PathBuf, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    Refresh(Option<u64>),
    Pull(u64),
    Link(String),
    Details {
        id: u64,
        summary: String,
    },
    Check {
        id: u64,
        url: String,
        summary: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    root: PathBuf,
    repo: String,
    sha: Option<String>,
    account: Option<String>,
}

fn repository(base: &str) -> Option<&str> {
    let repo = base.strip_prefix("https://github.com/")?;
    let (owner, name) = repo.split_once('/')?;
    let valid = |s: &str| {
        !matches!(s, "" | "." | "..")
            && s.len() <= 100
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    (valid(owner) && valid(name)).then_some(repo)
}

fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

impl App {
    fn delivery_source(&self) -> Option<Source> {
        let root = self.git.root.clone()?;
        let web = self.web_repo(None)?;
        let repo = repository(&web.base)?.to_owned();
        let sha = self
            .git
            .status
            .as_ref()
            .and_then(|status| status.oid.clone())
            .filter(|s| valid_sha(s));
        let account = self
            .state
            .git_account_for(Some(&root), "github.com")
            .filter(|a| a.forge == "github")
            .map(|a| a.username.clone());
        Some(Source {
            root,
            repo,
            sha,
            account,
        })
    }

    pub(in crate::app) fn open_github_delivery(&mut self) {
        self.load_delivery(None);
    }

    fn current_delivery(&self) -> Option<Arc<Source>> {
        let list = self.overlays.picker.git_forge.as_ref()?;
        match &list.kind {
            ForgeListKind::Delivery { ticket, .. } => Some(ticket.clone()),
            _ => None,
        }
    }
    pub(super) fn accept_delivery(&mut self, action: Action) {
        let Some(ticket) = self.current_delivery() else {
            return;
        };
        if self.delivery_source().as_ref() != Some(ticket.as_ref()) {
            if matches!(action, Action::Refresh(_)) {
                self.open_github_delivery();
            } else {
                self.receive_delivery(ticket, None, Vec::new());
            }
            return;
        }
        match action {
            Action::Refresh(number) => self.load_delivery(number),
            Action::Pull(number) => self.load_delivery(Some(number)),
            Action::Link(url) => self.open_web_link(url, false),
            Action::Check { id, url, summary } => {
                let rows = vec![
                    row(
                        t!("github-delivery-annotations"),
                        &ticket.repo,
                        Action::Details { id, summary },
                    ),
                    row(t!("github-delivery-open-log"), "", Action::Link(url)),
                    row(t!("github-delivery-back"), "", Action::Refresh(None)),
                ];
                self.open_forge_picker(ForgeList {
                    kind: ForgeListKind::Delivery { ticket, pull: true },
                    rows,
                });
            }
            Action::Details { id, summary } => self.show_check_output(ticket, id, summary),
        }
    }
    fn show_check_output(&mut self, source: Arc<Source>, id: u64, summary: String) {
        self.flash(t!("github-delivery-loading"));
        let worker = source.clone();
        self.prepare(
            move || {
                let rows = worker.token().and_then(|key| {
                    request(
                        &worker.repo,
                        key.as_deref(),
                        &format!("check-runs/{id}/annotations?per_page=50"),
                    )
                });
                annotation_text(summary, rows)
            },
            move |app, text| {
                if !app
                    .current_delivery()
                    .is_some_and(|t| Arc::ptr_eq(&t, &source))
                    || app.delivery_source().as_ref() != Some(&source)
                {
                    return;
                }
                app.close_picker();
                app.editor
                    .show_output(&format!("GitHub · {} · {id}", source.repo), &text);
                app.focus = crate::app::Focus::Editor;
                app.relayout();
                app.ensure_caret_visible();
                app.request_redraw();
            },
        );
    }
    fn load_delivery(&mut self, number: Option<u64>) {
        let Some(source) = self.delivery_source() else {
            self.flash(t!("github-delivery-repo"));
            return;
        };
        let ticket = Arc::new(source);
        self.open_forge_picker(ForgeList {
            kind: ForgeListKind::Delivery {
                ticket: ticket.clone(),
                pull: number.is_some(),
            },
            rows: vec![info(t!("github-delivery-loading"), &ticket.repo)],
        });
        let worker = ticket.clone();
        self.prepare(
            move || match worker.token() {
                Err(e) => vec![info(&e, "")],
                Ok(token) => load(&worker, number, |route| {
                    request(&worker.repo, token.as_deref(), route)
                }),
            },
            move |app, rows| app.receive_delivery(ticket, number, rows),
        );
    }
    fn receive_delivery(&mut self, ticket: Arc<Source>, number: Option<u64>, mut rows: Vec<Row>) {
        if !self
            .current_delivery()
            .is_some_and(|t| Arc::ptr_eq(&t, &ticket))
        {
            return;
        }
        let same = self.delivery_source().as_ref() == Some(&ticket);
        if !same {
            rows = vec![info(t!("github-delivery-changed"), "")];
        }
        let detail = match number.filter(|_| same) {
            Some(n) => format!("{} · #{n}", ticket.repo),
            None => ticket.repo.clone(),
        };
        rows.insert(
            0,
            row(
                t!("github-delivery-retry"),
                &detail,
                Action::Refresh(number.filter(|_| same)),
            ),
        );
        if number.is_some() {
            rows.push(row(t!("github-delivery-back"), "", Action::Refresh(None)));
        }
        if let Some(list) = &mut self.overlays.picker.git_forge {
            list.rows = rows;
        }
        self.filter_forge_picker();
        self.relayout();
        self.request_redraw();
    }
}
impl Source {
    fn token(&self) -> Result<Option<String>, String> {
        self.account
            .as_deref()
            .map(|user| {
                credentials::find_account("https://github.com", user)
                    .map(|c| c.password)
                    .ok_or_else(|| t!("git-account-token-missing").to_owned())
            })
            .transpose()
    }
}

fn annotation_text(mut text: String, annotations: Result<Json, String>) -> String {
    match annotations {
        Ok(json) => {
            for item in json.as_array().unwrap_or_default().iter().take(50) {
                let path = clean(field(item, "path"));
                let level = clean(field(item, "annotation_level"));
                let line = item
                    .get("start_line")
                    .and_then(Json::as_number)
                    .unwrap_or_default() as u64;
                let message: String = field(item, "message").chars().take(2048).collect();
                text.push_str(&format!("\n\n{path}:{line}  {level}\n{message}"));
            }
        }
        Err(e) => text.push_str(&format!("\n\n{e}")),
    }
    text
}

fn request(repo: &str, token: Option<&str>, route: &str) -> Result<Json, String> {
    let url = format!("https://api.github.com/repos/{repo}/{route}");
    let auth = token.map(|s| format!("Bearer {s}"));
    let mut headers = vec![
        ("Accept", "application/vnd.github+json"),
        ("X-GitHub-Api-Version", "2022-11-28"),
        ("User-Agent", "Inlay"),
    ];
    if let Some(a) = auth.as_deref() {
        headers.push(("Authorization", a));
    }
    let result = web::request(&HttpRequest {
        method: "GET",
        url: &url,
        headers: &headers,
        body: None,
        timeout_secs: 12,
        limit_bytes: 4 << 20,
    })
    .map_err(|e| e.message())?;
    if result.status != 200 {
        return Err(format!("HTTP {}", result.status));
    }
    std::str::from_utf8(&result.body)
        .ok()
        .and_then(Json::parse)
        .ok_or_else(|| t!("git-api-invalid-response").to_owned())
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(160).collect()
}
fn info(title: &str, detail: &str) -> Row {
    Row {
        title: clean(title),
        detail: clean(detail),
        action: ForgeRowAction::None,
    }
}
fn row(title: &str, detail: &str, action: Action) -> Row {
    Row {
        action: ForgeRowAction::Delivery(action),
        ..info(title, detail)
    }
}
fn field<'a>(item: &'a Json, name: &str) -> &'a str {
    item.get(name).and_then(Json::as_str).unwrap_or_default()
}
fn status(item: &Json) -> &str {
    match field(item, "conclusion") {
        "" => field(item, "status"),
        value => value,
    }
}
fn label(value: &str) -> String {
    let (mark, status) = match value {
        "success" => ("✓", t!("github-status-success")),
        "APPROVED" => ("✓", t!("github-status-approved")),
        "failure" => ("×", t!("github-status-failure")),
        "CHANGES_REQUESTED" => ("×", t!("github-status-changes")),
        "COMMENTED" => ("·", t!("github-status-commented")),
        "timed_out" => ("×", t!("github-status-timed-out")),
        "queued" => ("◷", t!("github-status-queued")),
        "in_progress" => ("◷", t!("github-status-running")),
        "waiting" | "pending" => ("◷", t!("github-status-waiting")),
        "skipped" => ("–", t!("github-status-skipped")),
        "cancelled" => ("–", t!("github-status-cancelled")),
        _ => ("·", value),
    };
    format!("{mark} {status}")
}

fn load(
    src: &Source,
    number: Option<u64>,
    get: impl Fn(&str) -> Result<Json, String> + Sync,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let base = format!("https://github.com/{}", src.repo);
    let mut sha = src.sha.clone();
    if let Some(n) = number {
        let link = format!("{base}/pull/{n}");
        match get(&format!("pulls/{n}")) {
            Ok(pr) => {
                sha = pr
                    .get("head")
                    .map(|h| field(h, "sha"))
                    .filter(|s| valid_sha(s))
                    .map(str::to_owned);
                rows.push(row(
                    &format!("#{n}  {}", field(&pr, "title")),
                    if pr.get("mergeable").and_then(Json::as_bool) == Some(false) {
                        t!("github-delivery-conflict")
                    } else {
                        match field(&pr, "state") {
                            "open" => t!("github-status-open"),
                            "closed" => t!("github-status-closed"),
                            state => state,
                        }
                    },
                    Action::Link(link),
                ));
                for user in pr
                    .get("requested_reviewers")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                {
                    rows.push(info(field(user, "login"), t!("github-delivery-requested")));
                }
            }
            Err(error) => {
                return vec![
                    info(t!("github-delivery-error"), &error),
                    row(t!("github-delivery-link"), "", Action::Link(link)),
                ];
            }
        }
    }
    // 各栏目独立失败；无 Actions 权限时仍能访问公开的 PR 和版本。
    let mut sections = Vec::new();
    if let Some(n) = number {
        sections.push((
            t!("github-delivery-reviews").to_string(),
            format!("pulls/{n}/reviews?per_page=100"),
            "reviews",
        ));
    } else {
        sections.push((
            t!("github-delivery-pulls").to_string(),
            "pulls?state=open&sort=updated&per_page=20".into(),
            "pulls",
        ));
    }
    if let Some(id) = sha.as_deref().filter(|s| valid_sha(s)) {
        sections.push((
            format!("{} · {}", t!("github-delivery-checks"), &id[..8]),
            format!("commits/{id}/check-runs?per_page=50"),
            "check_runs",
        ));
        sections.push((
            format!("{} · {}", t!("github-delivery-runs"), &id[..8]),
            format!("actions/runs?head_sha={id}&per_page=15"),
            "workflow_runs",
        ));
    }
    if sha.is_none() {
        rows.push(info(t!("github-delivery-no-head"), ""));
    }
    if number.is_none() {
        sections.push((
            t!("github-delivery-releases").to_string(),
            "releases?per_page=5".into(),
            "releases",
        ));
    }
    std::thread::scope(|scope| {
        let handles = sections
            .iter()
            .map(|(_, route, _)| scope.spawn(|| get(route)))
            .collect::<Vec<_>>();
        for ((heading, _, kind), handle) in sections.iter().zip(handles) {
            let result = match handle.join() {
                Ok(Ok(json)) => json,
                err => {
                    let error = err.ok().and_then(Result::err).unwrap_or_default();
                    rows.push(info(
                        heading,
                        &format!("{} · {error}", t!("github-delivery-error")),
                    ));
                    continue;
                }
            };
            let total = result.get("total_count").and_then(Json::as_number);
            let list = result.get(kind).unwrap_or(&result).as_array();
            let Some(items) = list else {
                rows.push(info(heading, t!("git-api-invalid-response")));
                continue;
            };
            rows.push(info(
                heading,
                if items.is_empty() {
                    t!("github-delivery-empty")
                } else if total.is_some_and(|count| count > items.len() as f64)
                    || match *kind {
                        "reviews" => items.len() >= 100,
                        "pulls" => items.len() >= 20,
                        "releases" => items.len() >= 5,
                        _ => false,
                    }
                {
                    t!("github-delivery-first-page")
                } else {
                    ""
                },
            ));
            // GitHub 的审阅记录按时间正序返回。区分历史记录与当前提交上的最新决定。
            let mut decisions = std::collections::HashSet::new();
            for offset in 0..items.len() {
                let item = if *kind == "reviews" {
                    &items[items.len() - 1 - offset]
                } else {
                    &items[offset]
                };
                let url = field(item, "html_url");
                let safe = url
                    .get(..base.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&base))
                    && url.as_bytes().get(base.len()) == Some(&b'/')
                    && !url.chars().any(|c| c.is_control() || c == '\\');
                let linked = |title: &str, detail: &str| {
                    if safe {
                        row(title, detail, Action::Link(url.into()))
                    } else {
                        info(title, detail)
                    }
                };
                let user = item
                    .get("user")
                    .map(|u| field(u, "login"))
                    .unwrap_or_default();
                let draft = item.get("draft").and_then(Json::as_bool) == Some(true);
                let entry = match *kind {
                    "pulls" => {
                        let Some(n) = item
                            .get("number")
                            .and_then(Json::as_number)
                            .map(|v| v as u64)
                        else {
                            continue;
                        };
                        let state = if draft {
                            t!("github-delivery-draft")
                        } else {
                            ""
                        };
                        row(
                            &format!("#{n}  {}", field(item, "title")),
                            &format!("{state}  {user}"),
                            Action::Pull(n),
                        )
                    }
                    "reviews" => {
                        let revision = field(item, "commit_id");
                        let status = field(item, "state");
                        let current = valid_sha(revision) && sha.as_deref() == Some(revision);
                        let decisive =
                            matches!(status, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED");
                        // 首批已满时还可能有后续决定，不能据此显示当前批准。
                        let latest = !decisive
                            || (items.len() < 100
                                && !user.is_empty()
                                && decisions.insert(user.to_ascii_lowercase()));
                        let mut title = label(status);
                        if !current || !latest {
                            let id = if valid_sha(revision) {
                                &revision[..8]
                            } else {
                                "?"
                            };
                            let text = title.split_once(' ').map_or(status, |(_, value)| value);
                            title = format!("{} {id} · {text}", t!("github-delivery-history"));
                        }
                        linked(&format!("{title}  {user}"), field(item, "body"))
                    }
                    "releases" => {
                        let state = if draft {
                            t!("github-delivery-draft")
                        } else if item.get("prerelease").and_then(Json::as_bool) == Some(true) {
                            t!("github-delivery-pre")
                        } else {
                            field(item, "published_at").get(..10).unwrap_or_default()
                        };
                        linked(field(item, "tag_name"), state)
                    }
                    _ => {
                        if Some(field(item, "head_sha")) != sha.as_deref() {
                            continue;
                        }
                        let details = if *kind == "workflow_runs" {
                            field(item, "head_branch")
                        } else {
                            item.get("output")
                                .map(|o| field(o, "title"))
                                .unwrap_or_default()
                        };
                        let title = format!("{}  {}", label(status(item)), field(item, "name"));
                        if *kind == "check_runs"
                            && safe
                            && let Some(id) = item.get("id").and_then(Json::as_number)
                        {
                            let output = item
                                .get("output")
                                .map(|o| field(o, "summary"))
                                .unwrap_or_default();
                            let summary = format!(
                                "{}  {}\n{}\n{}\n{}",
                                src.repo,
                                field(item, "head_sha"),
                                title,
                                details,
                                output.chars().take(16384).collect::<String>()
                            );
                            row(
                                &title,
                                details,
                                Action::Check {
                                    id: id as u64,
                                    url: url.to_owned(),
                                    summary,
                                },
                            )
                        } else {
                            linked(&title, details)
                        }
                    }
                };
                rows.push(entry);
            }
        }
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    fn src() -> Source {
        Source {
            root: "repo".into(),
            account: None,
            repo: "acme/repo".into(),
            sha: Some("a".repeat(40)),
        }
    }

    #[test]
    fn github_delivery_never_presents_an_old_review_as_current_approval() {
        let rows = load(&src(), Some(1), |path| {
            let json = match path {
                "pulls/1" => r#"{"head":{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}"#,
                path if path.starts_with("pulls/1/reviews") => {
                    r#"[{"user":{"login":"old-reviewer"},"commit_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","state":"APPROVED"}]"#
                }
                _ => "[]",
            };
            Ok(Json::parse(json).unwrap())
        });
        let entry = rows
            .iter()
            .find(|r| r.title.contains("old-reviewer"))
            .unwrap();
        assert!(
            entry.title.contains("aaaaaaaa") && !entry.title.contains('✓'),
            "{entry:?}"
        );
    }

    #[test]
    fn github_delivery_does_not_assume_a_full_page_has_the_latest_decision() {
        for count in [1, 100] {
            let review = r#"{"user":{"login":"dev"},"commit_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","state":"APPROVED"}"#;
            let reviews = format!("[{}]", vec![review; count].join(","));
            let rows = load(&src(), Some(1), |path| {
                Ok(Json::parse(match path {
                    "pulls/1" => r#"{"head":{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}"#,
                    path if path.starts_with("pulls/1/reviews") => &reviews,
                    _ => "[]",
                })
                .unwrap())
            });
            assert_eq!(
                rows.iter()
                    .any(|r| r.title.contains("dev") && r.title.contains('✓')),
                count == 1
            );
        }
    }

    #[test]
    fn github_delivery_uses_pr_head_and_rejects_unrelated_jobs_and_bad_links() {
        let sha = "b".repeat(40);
        let rows = load(&src(), Some(4), |route| {
            let data = match route {
                "pulls/4" => {
                    r#"{"head":{"sha":"SHA"},"title":"pull title","state":"open","mergeable":false,"requested_reviewers":[{"login":"reader"}]}"#
                }
                "pulls/4/reviews?per_page=100" => {
                    r#"[{"state":"APPROVED","user":{"login":"dev"},"html_url":"https://malicious.example/"}]"#
                }
                path if path.starts_with(&format!("commits/{sha}/")) => {
                    r#"{"check_runs":[{"id":1,"name":"tests","head_sha":"SHA","conclusion":"failure","output":{"summary":"broken test"},"html_url":"https://github.com/acme/repo/actions/runs/1/job/7"},{"name":"wrong commit","head_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#
                }
                path if path.contains(&format!("head_sha={sha}")) => return Err("HTTP 403".into()),
                other => panic!("{other}"),
            };
            Ok(Json::parse(&data.replace("SHA", &sha)).unwrap())
        });
        assert!(
            rows.iter()
                .any(|r| r.title.contains(t!("github-status-approved"))
                    && r.action == ForgeRowAction::None)
        );
        assert!(rows.iter().any(|r|matches!(&r.action,ForgeRowAction::Delivery(Action::Check{summary,..}) if summary.contains("broken test"))));
        assert!(rows.iter().any(|r| r.detail.contains("HTTP 403")));
        assert!(!rows.iter().any(|r| r.title.contains("wrong commit")));
        let body = annotation_text(
            "failed".to_owned(),
            Ok(
                Json::parse(r#"[{"path":"a.rs","start_line":12,"message":"missing value"}]"#)
                    .unwrap(),
            ),
        );
        assert!(body.contains("a.rs:12") && body.contains("missing value"));
    }

    #[test]
    fn github_delivery_does_not_follow_untrusted_remotes_or_overwrite_newer_views() {
        for remote in [
            "https://github.com.evil/a/b",
            "https://github.com/a/..",
            "https://github.com/a/b?token",
            "https://github.com/a/b/c",
        ] {
            assert!(repository(remote).is_none());
        }
        let mut app = App::for_test(Default::default(), Default::default());
        app.git.root = Some("repo".into());
        app.git.remote_list = vec![inlay_git::Remote {
            name: "origin".into(),
            url: "git@github.com:acme/repo.git".into(),
        }];
        let ticket = Arc::new(app.delivery_source().unwrap());
        assert_eq!(ticket.repo, "acme/repo");
        app.open_forge_picker(ForgeList {
            kind: ForgeListKind::Delivery {
                ticket: ticket.clone(),
                pull: false,
            },
            rows: vec![],
        });
        app.receive_delivery(
            Arc::new((*ticket).clone()),
            None,
            vec![info("outdated", "")],
        );
        assert!(
            app.overlays
                .picker
                .git_forge
                .as_ref()
                .unwrap()
                .rows
                .is_empty()
        );
        app.git.remote_list[0].url = "https://github.com/other/project".into();
        app.receive_delivery(ticket, None, vec![info("outdated", "")]);
        assert!(
            !app.overlays
                .picker
                .git_forge
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .any(|r| r.title == "outdated")
        );
    }
}
