//! 窗格中需要实际回收的预览工作。取消与释放由宿主和当前窗格共同控制。
use super::PreviewSession;
use crate::app::{Completion, UserEvent};
use crate::inlay::WindowProxy;
use inlay_host::{Cleanup, Ticket};
use inlay_tools::shell::Cancel;

/// 仅在实际派发下载或打开系统渲染线程时创建。工作线程不持有窗口或会话。
pub(super) struct Work {
    pub(super) cancel: Cancel,
    ticket: Ticket,
    done: Option<inlay_host::Completion>,
    proxy: Option<WindowProxy>,
}

impl PreviewSession {
    /// 退出窗格或被宿主撤销时停止工作。可同时关闭工作线程正在等候的请求通道。
    pub(super) fn work(
        &self,
        proxy: Option<WindowProxy>,
        stop: impl FnOnce() + 'static,
    ) -> Option<(Cleanup, Work)> {
        let cancel = Cancel::default();
        let signal = cancel.clone();
        let cleanup = self
            .handle
            .on_release(move || {
                signal.cancel();
                stop();
            })
            .ok()?;
        let work = Work {
            cancel,
            ticket: self.handle.ticket(0),
            done: Some(self.handle.background().ok()?),
            proxy,
        };
        Some((cleanup, work))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        // 同一文档可能在上一代回收期间重新打开。最后一名工作者退出后再尝试激活。
        drop(self.done.take());
        if self.ticket.cancelled()
            && let Some(proxy) = &self.proxy
        {
            let _ = proxy.send_event(UserEvent::Completed(Completion(Box::new(|app| {
                app.request_redraw();
            }))));
        }
    }
}
