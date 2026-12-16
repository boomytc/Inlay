//! 导出与导入设置：过滤退役字段后把用户级配置文件复制到其他位置，或用其他位置的文件替换配置文件。
//!
//! 只涉及配置文件（各项设置与快捷键）。状态文件记录本机的路径和对命令、仓库的许可，不导出也
//! 不导入：从文件导入许可会绕过执行命令前的确认。

use std::io;
use std::path::{Path, PathBuf};

use super::Config;
use crate::files::write_private;
use crate::json::Json;

/// [`import_config`] 的结果。
#[derive(Debug)]
pub struct Imported {
    /// 导入的文件中的配置。
    pub config: Config,
    /// 导入的文件中无法识别的项，均已忽略。
    pub problems: Vec<String>,
    /// 原配置文件另存的位置；原来没有配置文件或文件为空时为 `None`。
    pub backup: Option<PathBuf>,
}

/// 正常配置保留原文。重复键可能遮蔽旧配置，需按解析后的有效值重新输出。
fn filtered(mut text: String) -> io::Result<String> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let (mut root, _, duplicates) = Json::parse_jsonc_details(&text).ok_or_else(invalid)?;
    root.as_object().ok_or_else(invalid)?;
    if super::remove_retired(&mut root) || duplicates {
        text.clear();
        root.write_into(&mut text, 0);
        text.push('\n');
    }
    Ok(text)
}

/// 把配置文件 `config` 过滤后写入 `to`；`config` 不存在时写入空对象，即全部为默认值。
///
/// # Errors
///
/// `config` 无法读取、`to` 无法写入时返回对应的 `io::Error`。
pub fn export_config(config: &Path, to: &Path) -> io::Result<()> {
    let text = match std::fs::read_to_string(config) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => "{}\n".to_owned(),
        Err(e) => return Err(e),
    };
    write_private(to, filtered(text)?.as_bytes())
}

/// 用文件 `from` 替换配置文件 `config`：过滤退役项；原文件先另存为同目录下的
/// `config.json.bak`。
///
/// 无法识别的项与读入配置时相同，忽略并列在 [`Imported::problems`] 中。
///
/// # Errors
///
/// `from` 无法读取时返回对应的 `io::Error`；内容不是顶层为对象的 JSON（允许注释）时返回
/// [`io::ErrorKind::InvalidData`]，配置文件保持不变；另存或写入失败时返回对应的 `io::Error`。
pub fn import_config(from: &Path, config: &Path) -> io::Result<Imported> {
    PreparedImport::read(from)?.commit(config)
}

/// 已解析的导入快照。确认前不改动配置文件，确认后不再读取来源路径。
pub struct PreparedImport {
    text: String,
    config: Config,
    problems: Vec<String>,
}

impl PreparedImport {
    /// 读取并解析本次选择的文件。
    ///
    /// # Errors
    /// 读取失败或内容不是有效的 JSON 配置对象。
    pub fn read(from: &Path) -> io::Result<Self> {
        let text = filtered(std::fs::read_to_string(from)?)?;
        let (config, problems) = Config::parse(&text);
        Ok(Self {
            text,
            config,
            problems,
        })
    }

    /// 将要生效的配置，可用于检查受影响的模块。
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// 备份旧配置，写入用户确认过的快照。
    ///
    /// # Errors
    /// 读取、备份或原子写入失败时返回文件系统错误。
    pub fn commit(self, config: &Path) -> io::Result<Imported> {
        let backup = match std::fs::read(config) {
            Ok(old) if !old.trim_ascii().is_empty() => {
                let path = config.with_extension("json.bak");
                write_private(&path, &old)?;
                Some(path)
            }
            Ok(_) => None,
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        write_private(config, self.text.as_bytes())?;
        Ok(Imported {
            config: self.config,
            problems: self.problems,
            backup,
        })
    }
}

#[cfg(test)]
mod tests;
