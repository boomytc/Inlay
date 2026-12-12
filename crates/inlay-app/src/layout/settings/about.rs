//! 「关于」页的几何与内容：产品信息、版本号与各链接。

use inlay_i18n::t;

use super::Setting;
use crate::layout::SETTINGS_LOGO;
use cpui_render::Rect;

/// 链接文字与其后外链箭头之间的距离，加上箭头的宽度（逻辑像素）。
pub const LINK_ICON_W: f32 = 6.0 + 9.0;

/// 产品名称，与 README 的标题和 macOS 应用包的显示名一致：显示在「关于」页顶部、开始页，
/// 以及没有打开目录时的窗口标题中。命令行命令仍是小写的 `inlay`。
pub const PRODUCT_NAME: &str = "Inlay";

/// 「关于」页顶部产品信息的各部分：图标、名称所在的行、版本号所在的行，水平居中。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProductParts {
    /// 产品图标，边长 [`SETTINGS_LOGO`]。
    pub logo: Rect,
    /// 名称所在的行。
    pub name: Rect,
    /// 版本号所在的行。
    pub version: Rect,
}

impl ProductParts {
    /// 根据产品信息一行 `row` 计算各部分的位置（见 [`SETTINGS_PRODUCT_H`]）。
    pub fn new(row: Rect) -> ProductParts {
        let x = (row.x + (row.w - SETTINGS_LOGO) / 2.0).round();
        let logo = Rect::new(x, row.y + 20.0, SETTINGS_LOGO, SETTINGS_LOGO);
        let name = Rect::new(row.x, logo.bottom() + 10.0, row.w, 28.0);
        let version = Rect::new(row.x, name.bottom() + 2.0, row.w, 24.0);
        ProductParts {
            logo,
            name,
            version,
        }
    }

    /// 返回版本号实际占的区域：宽为文字宽 `text_w` 加左右各 10 的内边距，水平居中；悬停底色和
    /// 点击范围都取这一块。
    pub fn version_area(&self, text_w: f32) -> Rect {
        let w = (text_w + 20.0).min(self.version.w);
        let x = self.version.x + (self.version.w - w) / 2.0;
        Rect::new(x, self.version.y, w, self.version.h)
    }
}

/// 返回「关于」页顶部版本号一行的文字，例如「版本 0.1.368 (arm64)」。
pub fn version_line() -> String {
    t!("settings-version-line", version = version_label())
}

/// 返回「关于」页最下方的版权与许可声明，许可证标识取自 `Cargo.toml` 的 `license`。
pub fn legal_line() -> String {
    t!("settings-legal", license = env!("CARGO_PKG_LICENSE"))
}

/// 「关于」页的链接目标。更新日志在应用内打开，不需要网址。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutLink {
    ReleaseNotes,
    External(&'static str),
}

impl AboutLink {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReleaseNotes => t!("settings-release-notes-view"),
            Self::External(url) => {
                let name = url.trim_start_matches("https://");
                name.strip_prefix("github.com/").unwrap_or(name)
            }
        }
    }
}

/// 官网和仓库取自 Cargo.toml。许可标识是纯文字，没有链接目标。
pub fn about_link(setting: Setting) -> Option<AboutLink> {
    let url = match setting {
        Setting::ReleaseNotes => return Some(AboutLink::ReleaseNotes),
        Setting::Website => env!("CARGO_PKG_HOMEPAGE"),
        Setting::Repository => env!("CARGO_PKG_REPOSITORY"),
        _ => return None,
    };
    (!url.is_empty()).then_some(AboutLink::External(url))
}

/// 「关于」页的版本号：版本和处理器架构，例如「0.1.368 (arm64)」。
pub fn version_label() -> String {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    format!("{} ({arch})", inlay_version::VERSION)
}
