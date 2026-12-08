//! 「关于」页：产品图标及其淡入动画、链接、检查更新，以及复制版本信息。

use super::*;

/// 「关于」页「软件更新」一行的按钮，见 [`App::update_action`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateAction {
    /// 当前版本不检查更新：不显示按钮。
    None,
    /// 检查更新。
    Check,
    /// 正在检查：按钮变淡。
    Busy,
    /// 下载并安装找到的新版本。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Install,
    /// 正在下载：按钮仍是「更新」，变淡，进度写在说明行。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Downloading,
    /// 新版本已经准备好：重新启动。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Restart,
    /// 下载或安装失败：重新下载。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Retry,
}

impl UpdateAction {
    /// 更新状态为 `state` 时按钮做什么；`installs` 为真时应用能自己下载安装。
    pub(crate) fn of(state: &crate::inlay::UpdateState, installs: bool) -> Self {
        use crate::inlay::UpdateState;
        match state {
            UpdateState::Off => UpdateAction::None,
            UpdateState::Found(_) if installs => UpdateAction::Install,
            UpdateState::Downloading(..) if installs => UpdateAction::Downloading,
            UpdateState::Ready(_) if installs => UpdateAction::Restart,
            UpdateState::InstallFailed(_) if installs => UpdateAction::Retry,
            UpdateState::Checking | UpdateState::Downloading(..) | UpdateState::Ready(_) => {
                UpdateAction::Busy
            }
            _ => UpdateAction::Check,
        }
    }

    /// 按钮上的文字：与状态栏上的更新按钮相同。
    pub(crate) fn label(self) -> &'static str {
        match self {
            UpdateAction::None | UpdateAction::Check | UpdateAction::Busy => {
                t!("settings-check-now")
            }
            UpdateAction::Install | UpdateAction::Downloading => t!("workspace-status-update"),
            UpdateAction::Restart => t!("workspace-status-update-restart"),
            UpdateAction::Retry => t!("workspace-status-update-retry"),
        }
    }
}

impl App {
    /// 返回当前外观下边长为 `size`（物理像素）的产品图标（RGBA），按外观和边长缓存。
    pub(crate) fn product_logo(&mut self, size: u32) -> &[u8] {
        let dark = self.palette.dark;
        if self
            .settings
            .logo
            .as_ref()
            .is_none_or(|&(s, d, _)| (s, d) != (size, dark))
        {
            let source: &[u8] = if dark {
                include_bytes!("../../../assets/icon-dark.png")
            } else {
                include_bytes!("../../../assets/icon-light.png")
            };
            let rgba = inlay_preview::image::decode_bytes(source)
                .map(|pixels| inlay_preview::image::resize(&pixels, size, size).rgba)
                .unwrap_or_default();
            self.settings.logo = Some((size, dark, rgba));
        }
        self.settings.logo.as_ref().map_or(&[], |(_, _, rgba)| rgba)
    }

    /// 每帧绘制前调用：「关于」页刚显示出来时播放一次图标淡入动画。
    ///
    /// 设置浮层出现期间画的是开头的快照，动画等浮层出现之后再开始；动态效果关闭时不播放。
    pub(in crate::app) fn track_about_logo(&mut self) {
        if !self.settings.open {
            return;
        }
        let about = self.settings.selected.page() == crate::layout::SettingsPage::About
            && !self.settings_searching();
        if !about {
            self.settings.logo_played = false;
            self.motion.about_logo = None;
        } else if !std::mem::replace(&mut self.settings.logo_played, true) {
            let wait = match &self.settings.motion {
                Some((true, clock)) => super::animation::DIALOG_IN.mul_f32(1.0 - clock.linear()),
                _ => std::time::Duration::ZERO,
            };
            let total = wait + crate::app::setup::LOGO_FADE_IN;
            let delay = wait.as_secs_f32() / total.as_secs_f32();
            self.motion.about_logo = self.clock(total).map(|clock| (clock, delay));
        }
    }

    /// 返回「关于」页图标的不透明度；没有在播放动画时为 1。
    pub(crate) fn about_logo_opacity(&self) -> f32 {
        self.motion.about_logo.map_or(1.0, |(clock, delay)| {
            super::animation::stage(clock.linear(), delay, 1.0)
        })
    }

    /// 是否支持应用内更新：不支持时「关于」页只写明原因，不显示「检查更新」按钮。
    pub(crate) fn updates_supported(&self) -> bool {
        use crate::inlay::UpdateState;
        !matches!(*self.link.shared.update_state.borrow(), UpdateState::Off)
    }

    /// 打开「关于」页的链接 `setting`：更新日志在阅读标签中打开，其余的在浏览器中打开，打不开
    /// 时在状态栏说明原因。
    pub(in crate::app) fn settings_open_link(&mut self, setting: Setting) {
        self.settings.selected = setting;
        if setting == Setting::ReleaseNotes {
            return self.settings_open_release_notes();
        }
        let Some(url) = crate::layout::about_link(setting) else {
            return;
        };
        if let Err(e) = crate::system::open_url(&url) {
            self.notify(
                NoticeKind::Error,
                t!("settings-link-open-failed", error = e.to_string()),
            );
        }
    }

    /// 「关于」页「软件更新」一行的按钮现在做什么，见 [`UpdateAction`]。
    ///
    /// 找到新版本以后，应用能自己更新时（AppImage、Windows 的安装包）按钮接着下载安装、重新
    /// 启动，与状态栏上的更新按钮相同；由别处更新的安装（下载页、pacman、Scoop）仍是「检查
    /// 更新」，说明行写明从哪里更新。macOS 上更新在 Sparkle 的窗口里进行，按钮一直是检查更新。
    pub(crate) fn update_action(&self) -> UpdateAction {
        #[cfg(not(target_os = "macos"))]
        let installs = crate::updates::delivery() == Some(crate::updates::Delivery::Install);
        #[cfg(target_os = "macos")]
        let installs = false;
        UpdateAction::of(&self.link.shared.update_state.borrow(), installs)
    }

    /// 点击「关于」页「软件更新」一行的按钮，见 [`Self::update_action`]。
    pub(in crate::app) fn settings_check_updates(&mut self) {
        self.settings.selected = Setting::Updates;
        match self.update_action() {
            UpdateAction::None | UpdateAction::Busy | UpdateAction::Downloading => {}
            #[cfg(target_os = "macos")]
            _ => crate::macos::check_for_updates(true),
            #[cfg(not(target_os = "macos"))]
            UpdateAction::Check => crate::updates::check(),
            #[cfg(not(target_os = "macos"))]
            UpdateAction::Install | UpdateAction::Retry | UpdateAction::Restart => {
                self.update_now()
            }
        }
    }

    /// 取得找到的新版本（macOS 以外的平台；状态栏的更新按钮和「关于」页共用）：已经准备好时
    /// 重新启动，正在下载时不处理，否则开始下载安装。不由应用自己更新的安装改为打开下载页，
    /// Arch 包和 Scoop 装的提示用各自的命令更新。
    #[cfg(not(target_os = "macos"))]
    pub(in crate::app) fn update_now(&mut self) {
        use crate::inlay::UpdateState;
        use crate::updates::Delivery;
        let state = self.link.shared.update_state.borrow().clone();
        match state {
            UpdateState::Ready(_) => {
                crate::updates::restart();
                self.request_quit();
            }
            UpdateState::Downloading(..) => {}
            _ => match crate::updates::delivery() {
                Some(Delivery::Download) => {
                    let page = crate::release_notes::downloads(inlay_i18n::locale());
                    if let Err(e) = crate::system::open_url(page) {
                        self.notify(
                            NoticeKind::Error,
                            t!("preview-markdown-link-open-failed", error = e.to_string()),
                        );
                    }
                }
                Some(Delivery::Pacman) => self.flash(t!("workspace-status-update-pacman")),
                Some(Delivery::Scoop) => self.flash(t!("workspace-status-update-scoop")),
                _ => crate::updates::install(),
            },
        }
    }

    /// 把版本信息（[`crate::system::info::report`]：版本、架构和系统）复制到剪贴板，供问题反馈
    /// 使用，并在状态栏提示；`setting` 是「关于」页的版本号一行。
    pub(in crate::app) fn settings_copy_value(&mut self, setting: Setting) {
        self.settings.selected = setting;
        let report = crate::system::info::report(self.display_protocol());
        self.set_clipboard(report, false);
        self.flash(t!("settings-version-info-copied"));
    }

    /// 窗口所用的显示协议：Linux 上为 `Wayland` 或 `X11`，其他平台和没有窗口时为 `None`。
    fn display_protocol(&self) -> Option<&'static str> {
        #[cfg(target_os = "linux")]
        {
            use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
            let window = self.window.handle.as_ref()?;
            match window.display_handle().ok()?.as_raw() {
                RawDisplayHandle::Wayland(_) => Some("Wayland"),
                RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_) => Some("X11"),
                _ => None,
            }
        }
        #[cfg(not(target_os = "linux"))]
        None
    }
}
