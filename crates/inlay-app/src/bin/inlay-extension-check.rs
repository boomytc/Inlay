//! 扩展开发工具。复用图形应用的命令和主题解析器，不创建窗口或读取用户配置。

fn main() -> std::process::ExitCode {
    let Some(dir) = std::env::args_os().nth(1) else {
        return std::process::ExitCode::from(2);
    };
    match inlay_app::check_extension(std::path::Path::new(&dir)) {
        Ok(summary) => {
            println!("{summary}");
            std::process::ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("{reason}");
            std::process::ExitCode::FAILURE
        }
    }
}
