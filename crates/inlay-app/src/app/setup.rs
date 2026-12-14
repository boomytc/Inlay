//! 从开始页按需进入快速设置。外观和模块立即生效，完成第二页才应用快捷键。

use std::time::Duration;

use super::animation::stage;
use super::*;
use crate::keymap::Preset;

/// 「关于」页的图标入场时长。
pub(in crate::app) const LOGO_BUILD: Duration = Duration::from_millis(1100);

/// 点击「完成」之后从「快速设置」换到开始页的时长（毫秒）：前段「快速设置」淡出，后段开始页
/// 淡入，各自的起止见 [`outro_opacity`]。
///
/// 取自调参，没有在真实窗口中观察过：淡出约 170 毫秒、淡入约 210 毫秒，与设置浮层出现的时长
/// 相近。两段不重叠：两个页面的标题位置不同，同时半透明时标题叠成两层。
pub(in crate::app) const OUTRO: Duration = Duration::from_millis(380);

/// 「快速设置」中快捷键一页的状态。
#[derive(Debug, Default)]
pub(crate) struct SetupKeys {
    /// 仅当前窗口打开，重启不恢复。
    pub open: bool,
    /// 从设置页在已打开目录/标签的窗口中重新运行快速设置时，以覆盖编辑区的方式展示。
    pub overlay: bool,
    /// 是否在显示这一页。
    pub shown: bool,
    /// 本机可以导入快捷键的来源，进入这一页时查找。
    pub sources: Vec<crate::keymap::import::Source>,
    /// 选中的一项：开头几项依次是 [`Preset::ALL`] 中的方案，其后依次是各来源。
    pub choice: usize,
    /// 是否在这一页点击了「完成」：「快速设置」淡出时绘制的是这一页。
    pub leaving: bool,
}

impl App {
    pub(in crate::app) fn open_quick_setup(&mut self) {
        self.setup = SetupKeys {
            open: true,
            choice: Preset::ALL
                .iter()
                .position(|&preset| preset == crate::keymap::current_preset())
                .unwrap_or_default(),
            ..Default::default()
        };
        self.motion
            .animator
            .stop_tween(super::animation::AnimKey::SetupOutro);
        self.request_redraw();
    }

    /// 从设置页重新运行快速设置：关闭设置浮层；若当前窗口已打开目录或标签，则覆盖编辑区显示。
    pub(in crate::app) fn rerun_quick_setup(&mut self) {
        self.close_settings();
        self.open_quick_setup();
        if self.editor.workspace.is_some() || self.editor.active.is_some() {
            self.setup.overlay = true;
        }
        self.request_redraw();
    }

    pub(crate) fn setup_shown(&self) -> bool {
        self.setup.open
            && (self.setup.overlay
                || (self.editor.workspace.is_none() && self.editor.active.is_none()))
    }

    /// 处理开始页显示「快速设置」时的按键 `key`，返回是否已处理：回车等同于点击「继续」或
    /// 「完成」；在快捷键一页，上下键换选中的一项，`Esc` 回到上一页。
    pub(in crate::app) fn setup_key(&mut self, key: &winit::keyboard::Key) -> bool {
        use winit::keyboard::{Key, NamedKey};
        if !self.setup_shown() {
            return false;
        }
        let Key::Named(named) = key else {
            return false;
        };
        let last = Preset::ALL.len() + self.setup.sources.len() - 1;
        match (named, self.setup.shown) {
            (NamedKey::Enter, false) => self.setup_next(),
            (NamedKey::Enter, true) | (NamedKey::Escape, false) => self.finish_setup(),
            (NamedKey::Escape, true) => self.setup_back(),
            (NamedKey::ArrowUp, true) => self.setup_choose(self.setup.choice.saturating_sub(1)),
            (NamedKey::ArrowDown, true) => self.setup_choose((self.setup.choice + 1).min(last)),
            _ => return false,
        }
        true
    }

    /// 进入快捷键一页：查找本机可以导入快捷键的来源。
    pub(in crate::app) fn setup_next(&mut self) {
        self.setup.sources = crate::keymap::import::find_sources();
        self.setup.choice = self
            .setup
            .choice
            .min(Preset::ALL.len() + self.setup.sources.len() - 1);
        self.turn_setup_page(true);
    }

    /// 从快捷键一页回到上一页。
    pub(in crate::app) fn setup_back(&mut self) {
        self.turn_setup_page(false);
    }

    /// 换到「快速设置」的第一页或快捷键一页（`keys`）：当前一页先淡出，另一页随后淡入，与
    /// 结束快速设置的过渡相同（见 [`OUTRO`]）。
    fn turn_setup_page(&mut self, keys: bool) {
        if self.setup.shown != keys {
            self.setup.shown = keys;
            let clock = self.clock(OUTRO);
            self.motion
                .animator
                .start_tween(super::animation::AnimKey::SetupPage, clock);
        }
        self.request_redraw();
    }

    /// 在快捷键一页选中第 `choice` 项（见 [`SetupKeys::choice`]）。
    pub(in crate::app) fn setup_choose(&mut self, choice: usize) {
        self.setup.choice = choice;
        self.request_redraw();
    }

    /// 采用快捷键一页选中的一项：选用方案，或从来源导入（结果用提示说明）。
    fn apply_setup_keys(&mut self) {
        let choice = self.setup.choice;
        match Preset::ALL.get(choice) {
            Some(&preset) => self.set_keymap_preset(preset),
            None => {
                let index = choice - Preset::ALL.len();
                if let Some(source) = self.setup.sources.get(index).cloned() {
                    self.import_keymap_from(&source);
                }
            }
        }
    }

    /// 结束快速设置：开始页换回开始操作和最近目录，之后的启动不再显示。
    ///
    /// 「快速设置」先淡出，开始页随后淡入（见 [`OUTRO`]）；动态效果关闭时直接换过去。
    pub(in crate::app) fn finish_setup(&mut self) {
        self.setup.leaving = std::mem::take(&mut self.setup.shown);
        if self.setup.leaving {
            self.apply_setup_keys();
        }
        let was_overlay = std::mem::take(&mut self.setup.overlay);
        self.motion
            .animator
            .stop_tween(super::animation::AnimKey::SetupPage);
        if !was_overlay {
            let clock = self.clock(OUTRO);
            self.motion
                .animator
                .start_tween(super::animation::AnimKey::SetupOutro, clock);
        }
        self.setup.open = false;
        self.request_redraw();
    }
}

/// 返回结束快速设置的过渡进行到 `t`（0 到 1，未加缓动）时，「快速设置」和开始页各自的不透明度，
/// 0 到 1：前者在前 45% 淡出，后者在其后淡入。
pub(crate) fn outro_opacity(t: f32) -> (f32, f32) {
    (1.0 - stage(t, 0.0, 0.45), stage(t, 0.45, 1.0))
}
