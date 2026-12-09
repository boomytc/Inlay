//! 统一动画注册表：集中托管全应用的空间弹簧、时间曲线与 FLIP 布局跟踪，提供 $O(1)$ 级活跃检查与
//! 统一结算。

use cpui_render::Rect;

use super::Clock;
use super::layout_track::LayoutTrack;
use super::spring::{Spring, SpringPreset};

/// 由 [`Animator`] 集中托管的弹簧与时间曲线通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimKey {
    /// 首次设置开场动画。
    SetupIntro,
    /// 首次设置完成切到开始页动画。
    SetupOutro,
    /// 首次设置两页之间切换动画。
    SetupPage,
    /// 「关于」页应用图标入场动画。
    AboutLogo,
    /// 侧栏展开与收起动画。
    Sidebar,
    /// 差异跳转落点脉冲高亮。
    DiffPulse,
    /// Git 日志整体淡入。
    LogFade,
    /// Markdown 预览标题列表展开淡入。
    MarkdownTocFade,
    /// Markdown 预览标题列表收起淡出。
    MarkdownTocClose,
    /// Markdown 预览标题指示条明暗过渡。
    MarkdownTocGlow,
    /// Markdown 预览点击标题后正文标题闪烁高亮。
    MarkdownTocFlash,
    /// Markdown 预览锚点跳转闪烁高亮。
    MarkdownAnchorFlash,
    /// 位置浮窗打开动画。
    PickerPlacesIn,
    /// 自绘菜单第 `level` 级入场微位移与淡入。
    PopupEnter(usize),
    /// 右上角提示栈折叠/展开弹簧。
    NoticeExpand,
    /// 提示条编号 `id` 同源状态变形。
    NoticeMorph(u64),
    /// 提示条编号 `id` 水平拖拽释放回弹/飞出。
    NoticeDrag(u64),
}

/// 由 [`Animator`] 集中追踪的 FLIP 布局键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutKey {
    /// 设置页左侧分类导航选中底块。
    SettingsNavPill,
    /// 快速打开 / 命令面板选中行共享底块。
    PickerSelectedPill,
    /// 右上角编号为 `id` 的提示条尺寸/位置过渡。
    NoticeCard(u64),
}

/// 统一动画注册表：所有托管通道的弹簧、时间曲线与 FLIP 布局跟踪都在此处统一推进与清理。
#[derive(Default)]
pub struct Animator {
    springs: Vec<(AnimKey, Spring)>,
    tweens: Vec<(AnimKey, Clock)>,
    layouts: LayoutTrack<LayoutKey>,
}

impl Animator {
    /// 清除全部已经完成/收敛的弹簧、时间曲线与 FLIP 过渡。
    pub fn settle(&mut self) {
        self.springs.retain(|(_, spring)| !spring.done());
        self.tweens.retain(|(_, clock)| !clock.done());
        self.layouts.settle();
    }

    /// 是否有任何托管中的动画仍在运行。
    pub fn animating(&self) -> bool {
        self.springs.iter().any(|(_, s)| !s.done())
            || self.tweens.iter().any(|(_, c)| !c.done())
            || self.layouts.moving()
    }

    /// 启动或覆盖键 `key` 对应的像素弹簧；`animate` 为假时直接移除已有弹簧（回到终态）。
    pub fn spring_to(
        &mut self,
        key: AnimKey,
        from: f32,
        to: f32,
        preset: SpringPreset,
        animate: bool,
    ) {
        if !animate {
            self.stop_spring(key);
            return;
        }
        let spring = Spring::new(from, to, 0.0, preset);
        self.set_spring(key, spring);
    }

    /// 无缝重设归一化 `[0.0, 1.0]` 弹簧的目标；当前无弹簧时从 `fallback_from` 启动。
    pub fn retarget_unit(
        &mut self,
        key: AnimKey,
        fallback_from: f32,
        to: f32,
        preset: SpringPreset,
        animate: bool,
    ) {
        if !animate {
            self.stop_spring(key);
            return;
        }
        let next = match self.spring(key) {
            Some(prev) => prev.retarget_with(to, preset, 1.0),
            None => Spring::unit(fallback_from, to, preset),
        };
        self.set_spring(key, next);
    }

    /// 直接写入一个已构造好的弹簧 `spring`。
    pub fn set_spring(&mut self, key: AnimKey, spring: Spring) {
        if let Some((_, slot)) = self.springs.iter_mut().find(|(k, _)| *k == key) {
            *slot = spring;
        } else {
            self.springs.push((key, spring));
        }
    }

    /// 读取键 `key` 的弹簧；没有时返回 `None`。
    pub fn spring(&self, key: AnimKey) -> Option<Spring> {
        self.springs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, s)| *s)
    }

    /// 读取键 `key` 弹簧当前值；无活跃弹簧时返回 `fallback`。
    pub fn spring_value(&self, key: AnimKey, fallback: f32) -> f32 {
        self.spring(key).map_or(fallback, Spring::value)
    }

    /// 移除键 `key` 的弹簧。
    pub fn stop_spring(&mut self, key: AnimKey) {
        self.springs.retain(|(k, _)| *k != key);
    }

    /// 清除第 `from_level` 级及更深层自绘菜单的入场动画。
    pub fn stop_popup_enters(&mut self, from_level: usize) {
        self.springs
            .retain(|(k, _)| !matches!(k, AnimKey::PopupEnter(level) if *level >= from_level));
        self.tweens
            .retain(|(k, _)| !matches!(k, AnimKey::PopupEnter(level) if *level >= from_level));
    }

    /// 启动或覆盖键 `key` 的时间曲线；`clock` 为 `None` 时清除已有曲线。
    pub fn start_tween(&mut self, key: AnimKey, clock: Option<Clock>) {
        let Some(clock) = clock else {
            self.stop_tween(key);
            return;
        };
        if let Some((_, slot)) = self.tweens.iter_mut().find(|(k, _)| *k == key) {
            *slot = clock;
        } else {
            self.tweens.push((key, clock));
        }
    }

    /// 读取键 `key` 的时间曲线。
    pub fn tween(&self, key: AnimKey) -> Option<Clock> {
        self.tweens.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
    }

    /// 移除键 `key` 的时间曲线。
    pub fn stop_tween(&mut self, key: AnimKey) {
        self.tweens.retain(|(k, _)| *k != key);
    }

    /// 同时移除键 `key` 的弹簧与时间曲线。
    pub fn stop(&mut self, key: AnimKey) {
        self.stop_spring(key);
        self.stop_tween(key);
    }

    /// 追踪 FLIP 矩形。
    pub fn track_rect(
        &mut self,
        key: LayoutKey,
        target: Rect,
        preset: SpringPreset,
        animate: bool,
    ) -> Rect {
        self.layouts.track_rect(key, target, preset, animate)
    }

    /// 带频率倍率追踪 FLIP 矩形。
    pub fn track_rect_with_speed(
        &mut self,
        key: LayoutKey,
        target: Rect,
        preset: SpringPreset,
        speed: f32,
        animate: bool,
    ) -> Rect {
        self.layouts
            .track_rect_with_speed(key, target, preset, speed, animate)
    }

    /// 读取已记录 FLIP 矩形的当前插值。
    pub fn layout_rect(&self, key: LayoutKey, fallback: Rect) -> Rect {
        self.layouts.rect_value(key, fallback)
    }

    /// 立即对齐 FLIP 矩形到 `rect` 并清除过渡。
    pub fn snap_rect(&mut self, key: LayoutKey, rect: Rect) {
        self.layouts.snap_rect(key, rect);
    }

    /// 移除指定 FLIP 布局键。
    pub fn remove_layout(&mut self, key: LayoutKey) {
        self.layouts.remove(key);
    }
}
