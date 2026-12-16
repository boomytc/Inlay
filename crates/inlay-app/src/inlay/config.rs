//! 窗口间的配置提交和作用域结束。
use super::*;

impl Drop for Slot {
    fn drop(&mut self) {
        let shared = &self.app.link.shared;
        if shared.terminal_review.get() == Some(self.key) {
            shared.terminal_review.set(None);
        }
        shared.modules.close_window(self.key.scope_id());
    }
}

impl Inlay {
    /// 某个窗口改了设置（`config_rev` 变了）：把它的配置发给其他窗口。
    pub(super) fn sync_config(&mut self) {
        if let Some(key) = self.shared.terminal_review.get()
            && let Some(at) = self.windows.iter().position(|s| s.key == key)
        {
            let (before, rest) = self.windows.split_at_mut(at);
            let (source, after) = rest.split_first_mut().unwrap();
            let peers = before.iter().chain(after.iter()).map(|s| &s.app);
            source.app.review_terminal_change(peers);
        }
        let changed = self
            .windows
            .iter()
            .position(|s| s.app.store.config_rev != s.config_rev);
        let Some(from) = changed else {
            return;
        };
        let (before, rest) = self.windows.split_at_mut(from);
        let (source, after) = rest.split_first_mut().unwrap();
        source.config_rev = source.app.store.config_rev;
        for slot in before.iter_mut().chain(after) {
            slot.app.receive_published_config(&source.app);
            slot.config_rev = slot.app.store.config_rev;
        }
    }
}
