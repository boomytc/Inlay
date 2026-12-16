//! 将主机使用权绑定到实际窗口和操作。后台连接使用独立通道，成功才移交给选择器或工作区。

use super::{After, App, Reached, Stage, Target, remote};
use crate::askpass::Question;
use inlay_host::{Cleanup, ModuleHandle};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, Sender, channel},
};

type ResultMessage = Result<(Reached, remote::Session), String>;
type Signals = (Sender<ResultMessage>, Sender<Question>);

pub(super) struct Pending {
    pub(super) target: Target,
    pub(super) after: After,
    pub(super) stage: Arc<Mutex<Option<Stage>>>,
    pub(super) abort: remote::Abort,
    pub(super) outcome: Receiver<ResultMessage>,
    pub(super) questions: Receiver<Question>,
    pub(super) cancel: Cleanup,
}

impl Pending {
    pub(super) fn begin(
        owner: &ModuleHandle,
        target: Target,
        after: After,
    ) -> Option<(Box<Self>, Signals)> {
        let abort = remote::Abort::default();
        let cancel = abort.clone();
        let (result, outcome) = channel();
        let (ask, questions) = channel();
        let cancel = owner.on_release(move || cancel.abort()).ok()?;
        Some((
            Box::new(Self {
                target,
                after,
                stage: Arc::default(),
                abort,
                outcome,
                questions,
                cancel,
            }),
            (result, ask),
        ))
    }
}

#[derive(Default)]
pub(super) struct Uses {
    // 窗口可以同时编辑不同主机上的文件。同一目标只需一个窗口使用权。
    targets: HashMap<Target, (u64, Cleanup)>,
    // 选择在何处打开、确认切换或新建窗口期间，登记先于目录实际接管。
    handoff: Option<Cleanup>,
}

impl App {
    pub(super) fn remote_service(&self) -> Option<ModuleHandle> {
        self.native(
            inlay_modules::Builtin::Remote,
            inlay_modules::Scope::Window(self.module_window()),
            inlay_modules::Capability::Service,
            inlay_modules::Permission::Network,
        )
    }

    pub(super) fn retain_session(&self, session: remote::Session) -> Option<Cleanup> {
        self.remote_service()?
            .on_release(move || drop(session))
            .ok()
    }

    pub(super) fn stage_remote_session(&mut self, session: Option<remote::Session>) {
        self.remote.uses.handoff = session.and_then(|s| self.retain_session(s));
        self.link.shared.remote_changed.set(true);
    }

    /// 只在文档、目录或连接变化时执行。先让所有窗口取得新使用权，再统一释放旧的。
    pub(crate) fn sync_remote_sessions(&mut self, retired: &mut Vec<Cleanup>) {
        if !self.remote_enabled() || self.window.hidden {
            return;
        }
        let roots = self
            .editor
            .workspace
            .as_ref()
            .into_iter()
            .flat_map(|w| w.folders());
        let files = self
            .editor
            .documents
            .iter()
            .filter_map(|doc| doc.path.as_deref());
        let targets: HashSet<_> = roots
            .chain(files)
            .filter_map(inlay_backend::locate)
            .map(|at| at.target)
            .collect();
        let mut old = std::mem::take(&mut self.remote.uses.targets);
        for target in targets {
            let Some(session) = remote::acquire(&target) else {
                continue;
            };
            let generation = session.generation();
            let guard = match old.remove(&target) {
                Some((v, guard)) if v == generation => Some(guard),
                _ => self.retain_session(session),
            };
            if let Some(guard) = guard {
                self.remote.uses.targets.insert(target, (generation, guard));
            }
        }
        retired.extend(old.into_values().map(|(_, guard)| guard));
        if self.remote.uses.handoff.is_some() {
            let waiting = self.closing_pending() || self.overlays.alert.is_some();
            #[cfg(target_os = "macos")]
            let waiting = waiting
                || self
                    .window
                    .handle
                    .as_deref()
                    .is_some_and(crate::macos::has_sheet);
            if waiting {
                self.link.shared.remote_changed.set(true);
            } else {
                retired.extend(self.remote.uses.handoff.take());
            }
        }
    }

    /// 离屏窗口没有多窗口事件收尾，目录切换后就地交接。
    pub(in crate::app) fn remote_folder_changed(&mut self) {
        self.link.shared.remote_changed.set(true);
        if self.link.proxy.is_none() {
            self.sync_remote_sessions(&mut Vec::new());
        }
    }
}
