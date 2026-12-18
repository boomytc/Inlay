//! 查找 `git` 程序的测试：设置的程序、找不到时的原因、本机没有 `git` 时的仓库。

use super::*;

/// 设置的程序不存在时报告设置的写法，不退回 `PATH` 里的 `git`。
#[test]
fn a_missing_configured_program_is_reported_by_name() {
    let shell = Shell::with_vars(std::env::vars_os().collect());
    let missing = crate::test_util::scratch("no-git").join("bin").join("git");
    for program in [missing.to_str().unwrap(), "inlay-no-such-git-program"] {
        let error = Git::find_with(&shell, Some(program)).unwrap_err();
        assert_eq!(error, Unavailable::NotFound(program.to_owned()));
        assert!(error.to_string().contains(program), "{program}");
    }
}

/// 凭据助手的取值交给 shell 执行：路径加单引号，其中的单引号转义，反斜杠换成斜杠。
#[test]
fn the_credential_helper_value_quotes_the_program_for_the_shell() {
    use crate::locate::credential_helper_value;
    assert_eq!(
        credential_helper_value("/Applications/Inlay.app/Contents/MacOS/inlay"),
        "!'/Applications/Inlay.app/Contents/MacOS/inlay' git-credential"
    );
    assert_eq!(
        credential_helper_value(r"C:\Program Files\Inlay\inlay.exe"),
        "!'C:/Program Files/Inlay/inlay.exe' git-credential"
    );
    assert_eq!(
        credential_helper_value("/home/o'neil/inlay"),
        r"!'/home/o'\''neil/inlay' git-credential"
    );
}

/// 凭据助手经 `-c` 参数注入，不影响已有配置；已纳管主机先清空再挂上，本机与 WSL 均不依赖 `GIT_CONFIG_VALUE_*`。
#[test]
fn the_credential_helper_is_injected_via_config_args_for_local_and_wsl() {
    use crate::locate::{WSL_HELPER_ENV, add_credential_helper};

    // 本机路径：直接使用带单引号的绝对路径，先追加通用助手，再按主机清零并接管。
    let mut local = std::process::Command::new("git");
    let origins = vec!["https://github.com/".to_owned(), "bad\norigin".to_owned()];
    add_credential_helper(&mut local, Path::new("/opt/inlay"), &origins, false);
    let args: Vec<&str> = local.get_args().filter_map(|a| a.to_str()).collect();
    assert_eq!(
        args,
        [
            "-c",
            "credential.helper=!'/opt/inlay' git-credential",
            "-c",
            "credential.https://github.com.helper=",
            "-c",
            "credential.https://github.com.helper=!'/opt/inlay' git-credential",
        ]
    );
    assert!(local.get_envs().all(|(k, _)| k != "GIT_CONFIG_COUNT"));

    // WSL 路径：经 `INLAY_CREDENTIAL_HELPER` 环境变量传递路径，`-c` 参数避免空值环境变量被 `wsl.exe` 丢弃。
    let mut wsl = std::process::Command::new("wsl.exe");
    add_credential_helper(
        &mut wsl,
        Path::new(r"C:\Program Files\Inlay\inlay.exe"),
        &origins,
        true,
    );
    let wsl_args: Vec<&str> = wsl.get_args().filter_map(|a| a.to_str()).collect();
    assert_eq!(
        wsl_args,
        [
            "-c",
            r#"credential.helper=!"$INLAY_CREDENTIAL_HELPER" git-credential"#,
            "-c",
            "credential.https://github.com.helper=",
            "-c",
            r#"credential.https://github.com.helper=!"$INLAY_CREDENTIAL_HELPER" git-credential"#,
        ]
    );
    let envs: Vec<(String, String)> = wsl
        .get_envs()
        .filter_map(|(k, v)| Some((k.to_str()?.to_owned(), v?.to_str()?.to_owned())))
        .collect();
    assert!(envs.contains(&(
        WSL_HELPER_ENV.to_owned(),
        r"C:\Program Files\Inlay\inlay.exe".to_owned()
    )));
    assert!(envs.iter().all(|(k, _)| !k.starts_with("GIT_CONFIG_")));
}
