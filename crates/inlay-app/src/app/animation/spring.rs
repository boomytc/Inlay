//! 解析闭式阻尼弹簧：无积分漂移、$O(1)$ 求值、支持速度继承与测试固定时刻。
//!
//! 空间位移、尺寸、缩放和滑块类过渡使用 [`Spring`] 代替固定时长曲线：中途打断或换向时经
//! [`Spring::retarget`] 继承当前画面位置与瞬时速度，连续交互不跳变。任何弹簧均带严格收敛阈值与
//! [`MAX_SPRING_DURATION`] 硬上限，收敛后立即停止请求重绘。

use std::time::{Duration, Instant};

/// 弹簧运动的最长硬上限：超时即强制归位，避免极慢尾迹或时钟异常导致持续唤醒帧循环。
pub const MAX_SPRING_DURATION: Duration = Duration::from_millis(800);

/// 像素级弹簧的默认位移收敛阈值（逻辑像素）。
const PX_POS_EPS: f32 = 0.05;
/// 像素级弹簧的默认速度收敛阈值（逻辑像素/秒）。
const PX_VEL_EPS: f32 = 0.5;
/// 归一化 `[0.0, 1.0]` 标量弹簧的位移收敛阈值。
const UNIT_POS_EPS: f32 = 0.001;
/// 归一化 `[0.0, 1.0]` 标量弹簧的速度收敛阈值（单位/秒）。
const UNIT_VEL_EPS: f32 = 0.01;

/// 分档阻尼预设：按交互语义区分零回弹布局过渡与带微弱回弹的控件滑块。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpringPreset {
    /// 临界阻尼（零回弹，响应约 160–200 ms）：用于侧栏、目录展开、折叠、抽屉高度与面板展开。
    #[default]
    Layout,
    /// 临界阻尼（零回弹，响应约 210–250 ms）：用于模态浮层缩放、预览缩放与平缓大面积过渡。
    Gentle,
    /// 极轻微欠阻尼（约 140–160 ms，微弱自然回弹）：用于开关圆钮、分段滑块、标签与块拖放归位。
    Snappy,
}

impl SpringPreset {
    /// 返回阻尼比 `zeta` 与自然角频率 `omega`（弧度/秒）。
    const fn params(self) -> (f32, f32) {
        match self {
            SpringPreset::Layout => (1.0, 32.0),
            SpringPreset::Gentle => (1.0, 24.0),
            SpringPreset::Snappy => (0.88, 34.0),
        }
    }
}

/// 一维解析闭式阻尼弹簧。
///
/// 以目标位置为平衡点保存初始偏移 `from_offset = from - target` 与初始速度 `velocity`，在任意时刻
/// 按解析解直接求得位置与速度，不依赖上一帧的 `dt` 积分步长。
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    start: Instant,
    preset: SpringPreset,
    from_offset: f32,
    velocity: f32,
    target: f32,
    speed: f32,
    unit: bool,
    /// 测试中固定的已用时间，使截图每次都相同。
    #[cfg(test)]
    frozen: Option<Duration>,
}

impl Spring {
    /// 创建像素空间的一维弹簧，从 `from` 以初速度 `velocity`（逻辑像素/秒）过渡到 `to`。
    pub fn new(from: f32, to: f32, velocity: f32, preset: SpringPreset) -> Self {
        Self::with_speed(from, to, velocity, preset, 1.0, false)
    }

    /// 创建 `[0.0, 1.0]` 归一化标量弹簧（使用更紧的收敛阈值），从 `from` 过渡到 `to`。
    pub fn unit(from: f32, to: f32, preset: SpringPreset) -> Self {
        Self::with_speed(from, to, 0.0, preset, 1.0, true)
    }

    /// 创建带初始速度的 `[0.0, 1.0]` 归一化标量弹簧。
    pub fn unit_with_velocity(from: f32, to: f32, velocity: f32, preset: SpringPreset) -> Self {
        Self::with_speed(from, to, velocity, preset, 1.0, true)
    }

    /// 创建带频率倍率 `speed`（1.0 为默认，`> 1.0` 加快响应）的弹簧。
    pub fn with_speed(
        from: f32,
        to: f32,
        velocity: f32,
        preset: SpringPreset,
        speed: f32,
        unit: bool,
    ) -> Self {
        Self {
            start: Instant::now(),
            preset,
            from_offset: from - to,
            velocity,
            target: to,
            speed: speed.max(0.1),
            unit,
            #[cfg(test)]
            frozen: None,
        }
    }

    /// 返回已用时间固定为 `at` 的像素弹簧，仅用于测试。
    #[cfg(test)]
    pub(crate) fn stopped(from: f32, to: f32, preset: SpringPreset, at: Duration) -> Self {
        Self {
            frozen: Some(at),
            ..Self::new(from, to, 0.0, preset)
        }
    }

    /// 返回已用时间固定为 `at` 的归一化弹簧，仅用于测试。
    #[cfg(test)]
    pub(crate) fn stopped_unit(from: f32, to: f32, preset: SpringPreset, at: Duration) -> Self {
        Self {
            frozen: Some(at),
            ..Self::unit(from, to, preset)
        }
    }

    /// 在测试中将当前弹簧的已用时间固定为 `at`。
    #[cfg(test)]
    pub(crate) fn freeze(&mut self, at: Duration) {
        self.frozen = Some(at);
    }

    /// 返回目标位置。
    pub fn target(self) -> f32 {
        self.target
    }

    /// 返回从当前时刻起的已用时间；若启动时刻在未来（延迟动画），返回 `Duration::ZERO`。
    fn elapsed(self) -> Duration {
        #[cfg(test)]
        if let Some(at) = self.frozen {
            return at;
        }
        Instant::now().saturating_duration_since(self.start)
    }

    /// 将当前弹簧的启动时刻推迟 `delay`（用于先淡出后收起的错峰衔接）。
    pub fn delayed(mut self, delay: Duration) -> Self {
        self.start += delay;
        #[cfg(test)]
        if let Some(at) = &mut self.frozen {
            *at = at.saturating_sub(delay);
        }
        self
    }

    /// 按解析公式求经过时间 `t`（秒）时相对目标的偏移 `x(t)` 与速度 `v(t)`。
    fn evaluate_at(self, t: f32) -> (f32, f32) {
        let (zeta, base_omega) = self.preset.params();
        let omega = base_omega * self.speed;
        let x0 = self.from_offset;
        let v0 = self.velocity;

        if zeta >= 1.0 - 1e-4 {
            // 临界阻尼：x(t) = (A + B*t) * e^(-w*t)
            let a = x0;
            let b = v0 + omega * x0;
            let decay = (-omega * t).exp();
            let offset = (a + b * t) * decay;
            let vel = (b - omega * (a + b * t)) * decay;
            (offset, vel)
        } else {
            // 欠阻尼：x(t) = e^(-z*w*t) * (A*cos(wd*t) + B*sin(wd*t))
            let wd = omega * (1.0 - zeta * zeta).sqrt();
            let a = x0;
            let b = (v0 + zeta * omega * x0) / wd;
            let decay = (-zeta * omega * t).exp();
            let (sin, cos) = (wd * t).sin_cos();
            let offset = decay * (a * cos + b * sin);
            let vel =
                decay * ((-zeta * omega * a + wd * b) * cos + (-zeta * omega * b - wd * a) * sin);
            (offset, vel)
        }
    }

    fn thresholds(self) -> (f32, f32) {
        if self.unit {
            (UNIT_POS_EPS, UNIT_VEL_EPS)
        } else {
            (PX_POS_EPS, PX_VEL_EPS)
        }
    }

    /// 返回当前时刻的位置；已收敛时精确返回目标值。
    pub fn value(self) -> f32 {
        let elapsed = self.elapsed();
        if elapsed >= MAX_SPRING_DURATION {
            return self.target;
        }
        let (offset, vel) = self.evaluate_at(elapsed.as_secs_f32());
        let (pos_eps, vel_eps) = self.thresholds();
        if offset.abs() <= pos_eps && vel.abs() <= vel_eps {
            self.target
        } else {
            self.target + offset
        }
    }

    /// 返回当前时刻的速度（单位/秒）；已收敛时返回 `0.0`。
    pub fn velocity(self) -> f32 {
        let elapsed = self.elapsed();
        if elapsed >= MAX_SPRING_DURATION {
            return 0.0;
        }
        let (offset, vel) = self.evaluate_at(elapsed.as_secs_f32());
        let (pos_eps, vel_eps) = self.thresholds();
        if offset.abs() <= pos_eps && vel.abs() <= vel_eps {
            0.0
        } else {
            vel
        }
    }

    /// 弹簧是否已收敛（位置与速度均落入阈值内，或达到 [`MAX_SPRING_DURATION`]）。
    pub fn done(self) -> bool {
        let elapsed = self.elapsed();
        if elapsed >= MAX_SPRING_DURATION {
            return true;
        }
        let (offset, vel) = self.evaluate_at(elapsed.as_secs_f32());
        let (pos_eps, vel_eps) = self.thresholds();
        offset.abs() <= pos_eps && vel.abs() <= vel_eps
    }

    /// 无缝切换目标到 `new_target`，继承此刻的位置与瞬时速度。
    pub fn retarget(self, new_target: f32) -> Self {
        self.retarget_with(new_target, self.preset, self.speed)
    }

    /// 使用新的预设与频率倍率切换到 `new_target`，继承此刻的位置与瞬时速度。
    pub fn retarget_with(self, new_target: f32, preset: SpringPreset, speed: f32) -> Self {
        let current = self.value();
        let vel = self.velocity();
        Self::with_speed(current, new_target, vel, preset, speed, self.unit)
    }

    /// 返回从 `from` 到 `to` 在当前归一化弹簧下的插值（仅在 `self.unit` 语义下使用）。
    pub fn between(self, from: f32, to: f32) -> f32 {
        from + (to - from) * self.value()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critical_damping_never_overshoots() {
        let mut s = Spring::stopped(0.0, 100.0, SpringPreset::Layout, Duration::ZERO);
        for ms in (0..=400).step_by(5) {
            s.freeze(Duration::from_millis(ms));
            let v = s.value();
            assert!((0.0..=100.0).contains(&v), "at {ms}ms value={v}");
        }
        s.freeze(Duration::from_millis(400));
        assert!(s.done());
        assert_eq!(s.value(), 100.0);
    }

    #[test]
    fn snappy_spring_has_subtle_overshoot_and_settles() {
        let mut s = Spring::stopped(0.0, 100.0, SpringPreset::Snappy, Duration::ZERO);
        let mut max_val = 0.0_f32;
        for ms in (0..=400).step_by(5) {
            s.freeze(Duration::from_millis(ms));
            max_val = max_val.max(s.value());
        }
        assert!(max_val > 100.0 && max_val < 102.0, "max={max_val}");
        s.freeze(Duration::from_millis(400));
        assert!(s.done());
    }

    #[test]
    fn retarget_preserves_position_and_velocity() {
        let s = Spring::stopped(0.0, 200.0, SpringPreset::Layout, Duration::from_millis(60));
        let pos = s.value();
        let vel = s.velocity();
        assert!(pos > 10.0 && pos < 190.0);
        assert!(vel > 0.0);

        let mut next = s.retarget(50.0);
        next.freeze(Duration::ZERO);
        assert!((next.value() - pos).abs() < 1e-3);
        assert!((next.velocity() - vel).abs() < 1e-2);
    }

    #[test]
    fn hard_cap_always_settles() {
        let s = Spring::stopped(0.0, 100_000.0, SpringPreset::Gentle, MAX_SPRING_DURATION);
        assert!(s.done());
        assert_eq!(s.value(), 100_000.0);
        assert_eq!(s.velocity(), 0.0);
    }
}
