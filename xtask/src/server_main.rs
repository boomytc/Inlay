//! CI 单独构建远程服务时使用的轻量入口，共用 xtask 的平台选择和产物命名。

mod server;
mod support;

use support::{root, run};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = server::build(&args)?;
    println!("{}", out.display());
    Ok(())
}
