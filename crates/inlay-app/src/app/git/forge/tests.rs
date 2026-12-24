use std::path::Path;

use inlay_config::GitAccount;
use inlay_git::Remote;

use super::publish::valid_repo_name;
use super::{AuthFailure, classify_auth_failure};
use crate::app::App;
use crate::app::git::form::FormKind;

#[test]
fn classifies_https_and_ssh_authentication_failures() {
    assert_eq!(
        classify_auth_failure(
            "remote: Support for password authentication was removed on August 13, 2021.\n\
             fatal: Authentication failed for 'https://github.com/acme/demo.git/'"
        ),
        Some(AuthFailure::HttpsAuth(Some("github.com".to_owned())))
    );
    // 端到端验证 `inlay_git::parse::failure` 输出格式的 SSH 错误分类。
    assert_eq!(
        classify_auth_failure(
            "git@github.com: Permission denied (publickey). (Could not read from remote repository.)"
        ),
        Some(AuthFailure::SshKey)
    );
    assert_eq!(
        classify_auth_failure(
            "Host key verification failed. (Could not read from remote repository.)"
        ),
        Some(AuthFailure::SshKey)
    );
    // 本地化中文 Git 报错同样可识别并提取主机名。
    assert_eq!(
        classify_auth_failure("fatal: 'https://gitlab.corp.com/team/app.git/' 鉴权失败"),
        Some(AuthFailure::HttpsAuth(Some("gitlab.corp.com".to_owned())))
    );
    assert_eq!(
        classify_auth_failure("error: failed to push some refs to 'origin'"),
        None
    );
}

#[test]
fn validates_github_repository_names() {
    assert!(valid_repo_name("inlay"));
    assert!(valid_repo_name("my_repo-1.0"));
    assert!(!valid_repo_name(""));
    assert!(!valid_repo_name("-bad"));
    assert!(!valid_repo_name(".hidden"));
    assert!(!valid_repo_name("bad/name"));
    assert!(!valid_repo_name("bad name"));
    assert!(!valid_repo_name("repo.git"));
}

#[test]
fn preferred_accounts_respect_default_and_per_repo_override() {
    let mut app = App::for_test(Default::default(), Default::default());
    app.state.upsert_git_account(GitAccount {
        forge: "github".into(),
        host: "github.com".into(),
        username: "personal".into(),
        display_name: None,
        source: "oauth".into(),
        default: true,
    });
    app.state.upsert_git_account(GitAccount {
        forge: "github".into(),
        host: "github.com".into(),
        username: "work".into(),
        display_name: None,
        source: "pat".into(),
        default: false,
    });
    let repo_a = Path::new("/tmp/repo-a");
    let repo_b = Path::new("/tmp/repo-b");
    app.state
        .set_repo_git_account(repo_b, "github.com", Some("work"));

    assert_eq!(
        app.preferred_git_accounts(Some(repo_a)),
        vec![("https://github.com".to_owned(), "personal".to_owned())]
    );
    assert_eq!(
        app.preferred_git_accounts(Some(repo_b)),
        vec![("https://github.com".to_owned(), "work".to_owned())]
    );
}

#[test]
fn add_remote_dialog_requires_repo_and_prefills_origin() {
    let mut app = App::for_test(Default::default(), Default::default());
    // 非仓库目录不打开添加远程对话框。
    app.open_remote_dialog(None);
    assert!(app.overlays.form_dialog.is_none());

    app.git.root = Some("/tmp/demo".into());
    app.open_remote_dialog(None);
    let dialog = app.overlays.form_dialog.as_ref().unwrap();
    assert!(matches!(dialog.kind, FormKind::Remote { editing: None }));
    assert_eq!(dialog.name.text(), "origin");
    assert!(dialog.checkout);
}

#[test]
fn clone_and_pat_dialogs_disable_base_on_error_and_validate_non_github_username() {
    let mut app = App::for_test(Default::default(), Default::default());
    app.open_clone_dialog();
    let plan = app.form_plan(app.overlays.form_dialog.as_ref().unwrap());
    assert!(plan.base_enabled);
    app.overlays.form_dialog.as_mut().unwrap().error = Some("err".into());
    let plan = app.form_plan(app.overlays.form_dialog.as_ref().unwrap());
    assert!(!plan.base_enabled);
    app.close_form_dialog();

    // GitHub PAT 不必填写用户名，且错误/运行态下禁用底部「获取令牌…」按钮。
    app.open_pat_auth_dialog("github.com", None);
    {
        let dialog = app.overlays.form_dialog.as_mut().unwrap();
        dialog.second.set_text("ghp_token");
    }
    let plan = app.form_plan(app.overlays.form_dialog.as_ref().unwrap());
    assert!(plan.enabled);
    assert!(plan.base_enabled);
    app.overlays.form_dialog.as_mut().unwrap().error = Some("bad token".into());
    assert!(
        !app.form_plan(app.overlays.form_dialog.as_ref().unwrap())
            .base_enabled
    );
    app.close_form_dialog();

    // Bitbucket / 未知自建主机要求填写用户名，未知主机禁用「获取令牌…」按钮。
    app.open_pat_auth_dialog("bitbucket.org", None);
    {
        let dialog = app.overlays.form_dialog.as_mut().unwrap();
        dialog.second.set_text("app_password");
    }
    let plan = app.form_plan(app.overlays.form_dialog.as_ref().unwrap());
    assert!(!plan.enabled);
    assert!(plan.base_enabled);
    app.overlays
        .form_dialog
        .as_mut()
        .unwrap()
        .third
        .set_text("bb_user");
    assert!(
        app.form_plan(app.overlays.form_dialog.as_ref().unwrap())
            .enabled
    );
    app.close_form_dialog();

    app.open_pat_auth_dialog("git.unknown.example", None);
    {
        let dialog = app.overlays.form_dialog.as_mut().unwrap();
        dialog.second.set_text("tok");
    }
    let plan = app.form_plan(app.overlays.form_dialog.as_ref().unwrap());
    assert!(!plan.enabled);
    assert!(!plan.base_enabled);
    app.overlays
        .form_dialog
        .as_mut()
        .unwrap()
        .third
        .set_text("me");
    assert!(
        app.form_plan(app.overlays.form_dialog.as_ref().unwrap())
            .enabled
    );
    app.close_form_dialog();
}

#[test]
fn dialog_focus_is_field_returns_false_for_device_auth_and_buttons() {
    let mut app = App::for_test(Default::default(), Default::default());
    app.show_form_dialog(
        FormKind::DeviceAuth {
            host: "github.com".into(),
            code: Some("ABCD-1234".into()),
            uri: Some("https://github.com/login/device".into()),
        },
        crate::app::TextField::default(),
        crate::layout::DialogPart::Confirm,
    );
    assert!(!app.dialog_focus_is_field());
    assert!(app.focused_field().is_none());
    assert!(!app.takes_text());

    app.close_form_dialog();
    app.open_pat_auth_dialog("github.com", None);
    assert!(app.dialog_focus_is_field());
    assert!(app.takes_text());
    app.overlays.form_dialog.as_mut().unwrap().focus = crate::layout::DialogPart::Cancel;
    assert!(!app.dialog_focus_is_field());
    assert!(app.focused_field().is_none());
    assert!(!app.takes_text());
}

#[test]
fn remote_manager_picker_lists_remote_urls_and_actions() {
    let mut app = App::for_test(Default::default(), Default::default());
    app.git.root = Some("/tmp/demo".into());
    app.git.remote_list = vec![Remote {
        name: "origin".into(),
        url: "https://github.com/acme/demo.git".into(),
    }];
    app.open_remote_manager_picker();
    let list = app.overlays.picker.git_forge.as_ref().unwrap();
    assert!(
        list.rows
            .iter()
            .any(|r| { r.title == "origin" && r.detail == "https://github.com/acme/demo.git" })
    );
}

#[test]
fn publish_requires_a_successful_current_scan_and_distinguishes_empty_selection() {
    use super::publish::{Candidates, PublishGitHubForm, PublishSource};
    use super::{ForgeEvent, TextField};
    use crate::layout::DialogPart;
    let mut app = App::for_test(Default::default(), Default::default());
    let form = PublishGitHubForm {
        dir: "/tmp/test".into(),
        is_repo: true,
        source: PublishSource::Loading(1),
        files: Vec::new(),
        truncated: false,
        scroll: 0,
        account: GitAccount {
            forge: "github".into(),
            host: "github.com".into(),
            username: "test".into(),
            display_name: None,
            source: "pat".into(),
            default: true,
        },
        owners: Vec::new(),
        owner_index: 0,
    };
    let mut name = TextField::default();
    name.set_text("test");
    app.show_form_dialog(
        FormKind::PublishGitHub(Box::new(form)),
        name,
        DialogPart::Branch,
    );
    let plan = |app: &App| app.form_plan(app.overlays.form_dialog.as_ref().unwrap());
    let loaded = |app: &mut App, id, result| {
        assert!(
            app.git
                .forge
                .events
                .sender()
                .send(ForgeEvent::PublishCandidatesLoaded { id, result })
                .is_ok()
        );
        app.take_forge_events();
    };
    assert!(!plan(&app).enabled);
    app.submit_publish_github();
    assert!(app.git.branch.running.is_none());
    loaded(&mut app, 0, Ok(Candidates::Initial(vec![], false)));
    assert!(!plan(&app).enabled);
    loaded(&mut app, 1, Err("scan failed".into()));
    assert!(!plan(&app).enabled);
    app.submit_publish_github();
    assert!(app.git.branch.running.is_none());
    let FormKind::PublishGitHub(form) = &mut app.overlays.form_dialog.as_mut().unwrap().kind else {
        panic!()
    };
    assert_eq!(form.source, PublishSource::Failed("scan failed".into()));
    form.source = PublishSource::Loading(2);
    loaded(
        &mut app,
        2,
        Ok(Candidates::Initial(vec!["README.md".into()], false)),
    );
    assert!(plan(&app).enabled);
    assert_eq!(plan(&app).confirm, inlay_i18n::t!("git-publish-button"));
    app.toggle_publish_file(0);
    assert!(plan(&app).enabled);
    assert_eq!(
        plan(&app).confirm,
        inlay_i18n::t!("git-publish-create-empty")
    );
    loaded(
        &mut app,
        2,
        Ok(Candidates::Initial(vec!["late".into()], false)),
    );
    assert_eq!(
        plan(&app).confirm,
        inlay_i18n::t!("git-publish-create-empty")
    );
}

#[test]
fn publishing_reports_the_pushed_commit_or_an_empty_repository() {
    use super::{ForgeEvent, PublishedEvent, RemoteRepo};
    let account = GitAccount {
        forge: "github".into(),
        host: "github.com".into(),
        username: "test".into(),
        display_name: None,
        source: "pat".into(),
        default: true,
    };
    for oid in [None, Some("abc123456789".to_owned())] {
        let mut app = App::for_test(Default::default(), Default::default());
        app.git.forge.publish_id = 1;
        let repo = RemoteRepo {
            full_name: "test/demo".into(),
            owner: "test".into(),
            name: "demo".into(),
            description: String::new(),
            private: true,
            https_url: String::new(),
            ssh_url: String::new(),
            html_url: "https://example.invalid/test/demo".into(),
        };
        let expected = if oid.is_some() {
            inlay_i18n::t!("git-publish-done", repo = "test/demo", oid = "abc1234")
        } else {
            inlay_i18n::t!("git-publish-empty", repo = "test/demo")
        };
        let event = PublishedEvent {
            id: 1,
            dir: "/tmp/test".into(),
            account: account.clone(),
            repo_changed: false,
            created_repo: None,
            result: Ok((repo, oid)),
        };
        assert!(
            app.git
                .forge
                .events
                .sender()
                .send(ForgeEvent::Published(Box::new(event)))
                .is_ok()
        );
        app.take_forge_events();
        assert_eq!(app.notices.text(), Some(expected.as_str()));
    }
}
