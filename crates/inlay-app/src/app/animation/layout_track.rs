//! 轻量 FLIP 布局跟踪器：记录上一帧目标位置，目标变化时自动以弹簧从旧位置过渡到新位置。
//!
//! 底层使用紧凑的 `Vec` 槽位而非 `HashMap`，避免哈希与堆扩容开销；没有活跃弹簧时
//! [`LayoutTrack::moving`] 在线性扫描极小切片后立即返回 `false`。

use cpui_render::Rect;

use super::spring::{Spring, SpringPreset};

/// 视为位置/尺寸未变的最小差值（逻辑像素）。
const PIXEL_EPS: f32 = 0.5;

#[derive(Debug, Clone)]
struct RectSlot {
    last: Rect,
    axes: [Option<Spring>; 4],
}

#[derive(Debug, Clone)]
struct Slot<K> {
    key: K,
    rect: RectSlot,
}

/// 按紧凑键 `K` 追踪矩形布局变化的 FLIP 容器。
#[derive(Debug, Clone)]
pub struct LayoutTrack<K> {
    slots: Vec<Slot<K>>,
}

impl<K> Default for LayoutTrack<K> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<K: Copy + Eq> LayoutTrack<K> {
    /// 追踪矩形 `target`：只对实际发生变化的维度（`x`、`y`、`w`、`h`）挂弹簧，其余维度零开销。
    pub fn track_rect(
        &mut self,
        key: K,
        target: Rect,
        preset: SpringPreset,
        animate: bool,
    ) -> Rect {
        self.track_rect_with_speed(key, target, preset, 1.0, animate)
    }

    /// 带频率倍率 `speed` 追踪矩形 `target`。
    pub fn track_rect_with_speed(
        &mut self,
        key: K,
        target: Rect,
        preset: SpringPreset,
        speed: f32,
        animate: bool,
    ) -> Rect {
        let Some(slot) = self.slot_mut(key) else {
            self.slots.push(Slot {
                key,
                rect: RectSlot {
                    last: target,
                    axes: [None; 4],
                },
            });
            return target;
        };
        let rect = &mut slot.rect;
        if !animate {
            rect.last = target;
            rect.axes = [None; 4];
            return target;
        }
        let old = [rect.last.x, rect.last.y, rect.last.w, rect.last.h];
        let next = [target.x, target.y, target.w, target.h];
        let mut out = next;
        for i in 0..4 {
            let current = rect.axes[i].map_or(old[i], Spring::value);
            if (next[i] - old[i]).abs() > PIXEL_EPS {
                rect.axes[i] = Some(match rect.axes[i] {
                    Some(prev) => prev.retarget_with(next[i], preset, speed),
                    None => Spring::with_speed(current, next[i], 0.0, preset, speed, false),
                });
            }
            if let Some(spring) = rect.axes[i] {
                out[i] = spring.value();
            }
        }
        rect.last = target;
        Rect::new(out[0], out[1], out[2], out[3])
    }

    /// 读取已记录矩形 `key` 的当前插值；尚未记录时返回 `fallback`。
    pub fn rect_value(&self, key: K, fallback: Rect) -> Rect {
        let Some(rect) = self.slot(key).map(|s| &s.rect) else {
            return fallback;
        };
        let base = [rect.last.x, rect.last.y, rect.last.w, rect.last.h];
        let out: [f32; 4] = std::array::from_fn(|i| rect.axes[i].map_or(base[i], Spring::value));
        Rect::new(out[0], out[1], out[2], out[3])
    }

    /// 立刻将矩形 `key` 设为 `rect` 并清除过渡。
    pub fn snap_rect(&mut self, key: K, rect: Rect) {
        if let Some(slot) = self.slot_mut(key) {
            slot.rect = RectSlot {
                last: rect,
                axes: [None; 4],
            };
        } else {
            self.slots.push(Slot {
                key,
                rect: RectSlot {
                    last: rect,
                    axes: [None; 4],
                },
            });
        }
    }

    /// 清除已经收敛的弹簧，保留最后位置以便下次变化从该处过渡。
    pub fn settle(&mut self) {
        for slot in &mut self.slots {
            for axis in &mut slot.rect.axes {
                if axis.is_some_and(Spring::done) {
                    *axis = None;
                }
            }
        }
    }

    /// 是否有任何槽位正在弹簧过渡中。
    pub fn moving(&self) -> bool {
        self.slots.iter().any(|slot| {
            slot.rect
                .axes
                .iter()
                .any(|a| a.is_some_and(|sp| !sp.done()))
        })
    }

    /// 移除指定键的记录（元素消失后调用，避免列表无限增长）。
    pub fn remove(&mut self, key: K) {
        self.slots.retain(|slot| slot.key != key);
    }

    fn slot(&self, key: K) -> Option<&Slot<K>> {
        self.slots.iter().find(|slot| slot.key == key)
    }

    fn slot_mut(&mut self, key: K) -> Option<&mut Slot<K>> {
        self.slots.iter_mut().find(|slot| slot.key == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum TestKey {
        Box,
        Pill,
    }

    #[test]
    fn first_track_snaps_and_second_animates() {
        let mut track = LayoutTrack::default();
        let a = Rect::new(0.0, 10.0, 100.0, 24.0);
        assert_eq!(
            track.track_rect(TestKey::Box, a, SpringPreset::Layout, true),
            a
        );
        assert!(!track.moving());

        let b = Rect::new(0.0, 50.0, 100.0, 24.0);
        let mid = track.track_rect(TestKey::Box, b, SpringPreset::Layout, true);
        assert!(track.moving());
        assert_eq!(mid.x, 0.0);
        assert_eq!(mid.w, 100.0);
        assert_eq!(mid.h, 24.0);
        assert!((mid.y - 10.0).abs() < 5.0);
    }

    #[test]
    fn disabled_animation_clears_active_springs() {
        let mut track = LayoutTrack::default();
        let start = Rect::new(0.0, 0.0, 80.0, 24.0);
        let next = Rect::new(0.0, 100.0, 80.0, 24.0);
        let snapped = Rect::new(0.0, 120.0, 80.0, 24.0);
        track.track_rect(TestKey::Pill, start, SpringPreset::Snappy, true);
        track.track_rect(TestKey::Pill, next, SpringPreset::Snappy, true);
        assert!(track.moving());

        let settled = track.track_rect(TestKey::Pill, snapped, SpringPreset::Snappy, false);
        assert_eq!(settled, snapped);
        assert!(!track.moving());
    }
}
