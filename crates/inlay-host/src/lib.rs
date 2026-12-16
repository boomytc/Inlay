//! 界面线程上的模块宿主。每个模块与作用域只建立一个实例，宿主只持弱引用。
//! 后台工作只携带可取消的任务代号，不延长模块寿命。
use inlay_modules::{Activation, Builtin, ModuleId, ModuleSpec, Modules, Permission, Scope};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// 激活或注册失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleError {
    /// 用户已关闭。
    Disabled,
    /// 旧代实例仍有独占资源，不接受新请求。
    Releasing,
    /// 已结束的实例不能再取得资源。
    Released,
    /// 清单不合法、重复或依赖成环。
    Invalid(String),
    /// 不在能力上限之内。
    Denied,
    /// 上次失败，需显式重试。
    Failed(String),
}

/// 校验静态注册表。
///
/// # Errors
/// 重复名称、依赖缺失或成环、开关与注册表不一致。
pub fn check() -> Result<(), ModuleError> {
    fn walk(b: Builtin, stack: &mut HashSet<Builtin>) -> Result<(), ModuleError> {
        if !stack.insert(b) {
            return Err(ModuleError::Invalid(b.spec().id.as_str().into()));
        }
        for &dep in b.spec().requires {
            walk(dep, stack)?
        }
        stack.remove(&b);
        Ok(())
    }
    let mut ids = HashSet::new();
    for &b in Builtin::ALL {
        let s = b.spec();
        if !ids.insert(&s.id) || s.capabilities.is_empty() {
            return Err(ModuleError::Invalid(s.id.as_str().into()));
        }
        walk(b, &mut HashSet::new())?;
    }
    for m in inlay_modules::Module::ALL {
        if m.builtin().spec().switch != Some(m) {
            return Err(ModuleError::Invalid(m.builtin().spec().id.as_str().into()));
        }
    }
    Ok(())
}

type Key = (ModuleId, Scope);
#[derive(Default)]
struct Store {
    generation: u64,
    slots: HashMap<Key, Weak<Instance>>,
    retiring: HashMap<Key, (Arc<AtomicUsize>, Activation)>,
    errors: HashMap<Key, String>,
    packages: BTreeMap<ModuleId, (ModuleSpec, String, String)>,
}
/// 各窗口共享。注册和资源操作不创建专属线程。
#[derive(Default, Clone)]
pub struct Host(Rc<RefCell<Store>>);
impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("active", &self.0.borrow().slots.len())
            .finish()
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
/// 可观察的实例状态。
pub enum Phase {
    /// 正在启动，允许其他使用者加入。
    Starting,
    /// 已就绪。
    Running,
    /// 已失败，需显式重试。
    Failed,
    /// 已停止接收工作，等待独占资源析构。
    Releasing,
    /// 已作废，不再接受回调。
    Released,
}

/// 当前使用的模块及其资源数量。
#[derive(Debug)]
pub struct Diagnostic {
    /// 注册身份。
    pub id: ModuleId,
    /// 实例所属范围。
    pub scope: Scope,
    /// 当前阶段。
    pub phase: Phase,
    /// 当前实例资源计数。
    pub resources: usize,
    /// 最后一次失败信息。
    pub error: Option<String>,
    /// 触发条件。
    pub reason: Activation,
    /// 实现版本。
    pub version: String,
}

struct Instance {
    owner: Weak<RefCell<Store>>,
    key: Key,
    generation: u64,
    ready: Cell<bool>,
    revoked: Arc<AtomicBool>,
    resources: Cell<usize>,
    reason: Activation,
    next: Cell<u64>,
    work: OnceCell<Arc<AtomicUsize>>,
    callbacks: RefCell<BTreeMap<u64, Box<dyn FnOnce()>>>,
}
impl Instance {
    fn revoke(&self) {
        if self.revoked.swap(true, Ordering::AcqRel) {
            return;
        }
        // 关闭准入以后再调用外部清理逻辑。回调可以查询诊断、丢弃其他租约或再次撤销。
        let retiring = std::mem::take(&mut *self.callbacks.borrow_mut());
        for callback in retiring.into_values() {
            callback();
            self.release();
        }
        self.retire_if_empty();
    }

    fn release(&self) {
        self.resources.set(self.resources.get() - 1);
        self.retire_if_empty();
    }

    fn retire_if_empty(&self) {
        if self.resources.get() != 0 || !self.revoked.load(Ordering::Acquire) {
            return;
        }
        if let Some(store) = self.owner.upgrade() {
            let mut store = store.borrow_mut();
            if store
                .slots
                .get(&self.key)
                .is_some_and(|w| std::ptr::eq(w.as_ptr(), self))
            {
                store.slots.remove(&self.key);
                if let Some(work) = self.work.get().filter(|c| c.load(Ordering::Acquire) > 0) {
                    store
                        .retiring
                        .insert(self.key.clone(), (work.clone(), self.reason));
                }
            }
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.revoke();
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        for active in self.slots.values().filter_map(Weak::upgrade) {
            active.revoke();
        }
    }
}

/// 一个使用者。所有使用者释放后结束本代任务。
#[derive(Clone)]
pub struct ModuleHandle(Rc<Instance>);
impl std::fmt::Debug for ModuleHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.key.fmt(f)
    }
}

/// 可以发送到后台，后台不持有窗口或服务。
#[derive(Debug, Clone)]
pub struct Ticket {
    generation: u64,
    revision: u64,
    revoked: Arc<AtomicBool>,
}
impl Ticket {
    /// 模块已释放或被替代。
    pub fn cancelled(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }
}

impl ModuleHandle {
    /// 进入可用状态。多个等待者只有首次转换返回真。
    pub fn ready(&self) -> bool {
        self.phase() == Phase::Starting && !self.0.ready.replace(true)
    }
    /// 当前阶段。
    pub fn phase(&self) -> Phase {
        if self.0.revoked.load(Ordering::Acquire) {
            if self.0.resources.get() == 0 && self.in_flight() == 0 {
                Phase::Released
            } else {
                Phase::Releasing
            }
        } else if self.0.ready.get() {
            Phase::Running
        } else {
            Phase::Starting
        }
    }
    /// 终止本代的所有回调，并记录错误。
    pub fn fail(&self, reason: String) {
        if matches!(self.phase(), Phase::Released | Phase::Releasing) {
            return;
        }
        if let Some(store) = self.0.owner.upgrade() {
            let mut store = store.borrow_mut();
            store.errors.insert(self.0.key.clone(), reason);
        }
        self.0.revoke();
    }
    /// 发出一个文档版本的任务。
    pub fn ticket(&self, revision: u64) -> Ticket {
        Ticket {
            generation: self.0.generation,
            revision,
            revoked: self.0.revoked.clone(),
        }
    }
    /// 检查宿主、实例、作用域与当前版本。
    pub fn accepts(&self, ticket: &Ticket, revision: u64) -> bool {
        ticket.revision == revision
            && ticket.generation == self.0.generation
            && Arc::ptr_eq(&self.0.revoked, &ticket.revoked)
            && !ticket.cancelled()
    }
    fn in_flight(&self) -> usize {
        self.0.work.get().map_or(0, |c| c.load(Ordering::Acquire))
    }
    /// 为实际占用资源的后台任务取得退出凭据。工作线程不持有 UI 或实例引用。
    /// 适用于互斥服务的回收，纯计算结果只需要版本票据。
    ///
    /// # Errors
    /// 该代已被撤销。
    pub fn background(&self) -> Result<Completion, ModuleError> {
        if self.0.revoked.load(Ordering::Acquire) {
            return Err(ModuleError::Released);
        }
        let c = self.0.work.get_or_init(Default::default);
        c.fetch_add(1, Ordering::AcqRel);
        Ok(Completion(c.clone()))
    }
    fn admit(&self) -> Result<(), ModuleError> {
        match self.phase() {
            Phase::Released => Err(ModuleError::Released),
            Phase::Releasing => Err(ModuleError::Releasing),
            _ => {
                self.0.resources.set(self.0.resources.get() + 1);
                Ok(())
            }
        }
    }
    /// 绑定可同步撤销的操作，例如取消、退订。结束作用域或丢弃令牌都会执行，恰好一次。
    ///
    /// # Errors
    /// 旧代不接受资源，调用方仍需处理尚未发出的操作。
    pub fn on_release(&self, cleanup: impl FnOnce() + 'static) -> Result<Cleanup, ModuleError> {
        self.admit()?;
        let id = self.0.next.get();
        self.0.next.set(id + 1);
        self.0.callbacks.borrow_mut().insert(id, Box::new(cleanup));
        Ok(Cleanup {
            owner: self.clone(),
            id,
        })
    }
    /// 独占资源在业务代码还持有借用时不能被强行移走。宿主等到其析构后才允许重启。
    /// 要提前中断阻塞操作时，另外绑定可共享的取消信号。
    ///
    /// # Errors
    /// 旧代拒绝申请并立即清理传入的资源。
    pub fn try_own<T>(
        &self,
        mut value: T,
        cleanup: fn(&mut T),
    ) -> Result<ResourceLease<T>, ModuleError> {
        if let Err(err) = self.admit() {
            cleanup(&mut value);
            return Err(err);
        }
        Ok(ResourceLease {
            value,
            cleanup,
            counter: Counter(self.clone()),
        })
    }
}

/// 由回收线程持有直到进程真正退出。可以跨线程转移，不能复制。
#[derive(Debug)]
#[must_use]
pub struct Completion(Arc<AtomicUsize>);
impl Drop for Completion {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}
/// 可撤销订阅的持有者。
#[must_use]
#[derive(Debug)]
pub struct Cleanup {
    owner: ModuleHandle,
    id: u64,
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        let callback = self.owner.0.callbacks.borrow_mut().remove(&self.id);
        if let Some(callback) = callback {
            callback();
            self.owner.0.release();
        }
    }
}

#[derive(Debug)]
struct Counter(ModuleHandle);
impl Drop for Counter {
    fn drop(&mut self) {
        self.0.0.release();
    }
}

/// 带资源计数的所有权。字段按声明顺序析构，确保在资源析构期间仍可观察到计数。
#[derive(Debug)]
pub struct ResourceLease<T> {
    value: T,
    cleanup: fn(&mut T),
    counter: Counter,
}
impl<T> ResourceLease<T> {
    /// 资源所属的实例。
    pub fn owner(&self) -> &ModuleHandle {
        &self.counter.0
    }
}
impl<T> std::ops::Deref for ResourceLease<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}
impl<T> std::ops::DerefMut for ResourceLease<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}
impl<T> Drop for ResourceLease<T> {
    fn drop(&mut self) {
        (self.cleanup)(&mut self.value);
    }
}

impl Host {
    /// 用户在设置中禁用、卸载或替换了实例。
    pub fn revoke(&self, id: &ModuleId, scope: Scope) {
        let key = (id.clone(), scope);
        let instance = {
            let mut store = self.0.borrow_mut();
            store.errors.remove(&key);
            store.slots.get(&key).and_then(Weak::upgrade)
        };
        if let Some(inst) = instance {
            inst.revoke();
        }
    }
    /// 窗口真正退出时清理它的失败记录、工作区、文档和窗口服务，其他窗口不受影响。
    pub fn close_window(&self, window: u64) {
        self.close_matching(|s| matches!(s,Scope::Window(id)|Scope::Workspace(id)|Scope::Document(id,_) if id==window));
    }
    /// 结束指定范围，包括该范围内失败的实例。
    pub fn close_scope(&self, scope: Scope) {
        self.close_matching(|s| s == scope);
    }
    fn close_matching(&self, matches: impl Fn(Scope) -> bool) {
        let closing: Vec<_> = {
            let mut store = self.0.borrow_mut();
            store.errors.retain(|(_, s), _| !matches(*s));
            store
                .slots
                .iter()
                .filter(|((_, s), _)| matches(*s))
                .filter_map(|(_, w)| w.upgrade())
                .collect()
        };
        for active in closing {
            active.revoke();
        }
    }
    /// 注册外部声明。原子更新，仅在版本变化或卸载后作废原来的实例。
    ///
    /// # Errors
    /// 非声明式能力、无效标识或重复包。
    pub fn extensions(
        &self,
        items: impl IntoIterator<Item = (ModuleSpec, String)>,
    ) -> Result<(), ModuleError> {
        self.installations(items.into_iter().map(|(s, v)| (s, v.clone(), v)))
    }

    /// 按实际载入的快照标识更换整份目录。同版本重装或损坏升级回退同样会使旧票据失效。
    ///
    /// # Errors
    /// 清单包含非声明式能力、非法 ID、空摘要或重复项。校验失败时原目录不变。
    pub fn installations(
        &self,
        items: impl IntoIterator<Item = (ModuleSpec, String, String)>,
    ) -> Result<(), ModuleError> {
        let mut next = BTreeMap::new();
        for (spec, version, digest) in items {
            let id = spec.id.clone();
            let Some(safe) = ModuleSpec::extension(id.as_str(), spec.capabilities.into_owned())
            else {
                return Err(ModuleError::Denied);
            };
            if digest.is_empty()
                || version.is_empty()
                || safe.capabilities.is_empty()
                || next.insert(id.clone(), (safe, version, digest)).is_some()
            {
                return Err(ModuleError::Invalid(id.as_str().into()));
            }
        }
        let old = std::mem::replace(&mut self.0.borrow_mut().packages, next);
        for (id, (spec, version, digest)) in old {
            if !self.0.borrow().packages.get(&id).is_some_and(|(s, v, h)| {
                *v == version && *h == digest && s.capabilities == spec.capabilities
            }) {
                self.revoke(&id, Scope::Application);
            }
        }
        Ok(())
    }
    /// 声明式资源的使用权。
    ///
    /// # Errors
    /// 未注册、已禁用或上次启动失败。
    pub fn extension(&self, id: &ModuleId) -> Result<(ModuleHandle, bool), ModuleError> {
        if !self.0.borrow().packages.contains_key(id) {
            return Err(ModuleError::Disabled);
        }
        self.join((id.clone(), Scope::Application), Activation::Enabled, false)
    }
    /// 按能力和权限同时取得使用权，不能用某个模块的一项授权访问未声明能力。
    ///
    /// # Errors
    /// 能力未声明、权限不足、模块关闭、上次失败或仍在回收中。
    pub fn acquire(
        &self,
        enabled: Modules,
        module: Builtin,
        scope: Scope,
        capability: inlay_modules::Capability,
        permission: Permission,
    ) -> Result<(ModuleHandle, bool), ModuleError> {
        if !module.spec().capabilities.contains(&capability) {
            return Err(ModuleError::Denied);
        }
        self.activate(enabled, module, scope, permission, false)
    }
    /// 取得一个实例。布尔值表示该调用方负责首次启动，其他使用者只加入。
    ///
    /// # Errors
    /// 关闭的模块、未声明权限和未经重试的失败。
    pub fn activate(
        &self,
        enabled: Modules,
        module: Builtin,
        scope: Scope,
        permission: Permission,
        retry: bool,
    ) -> Result<(ModuleHandle, bool), ModuleError> {
        let spec = module.spec();
        fn available(enabled: Modules, spec: &ModuleSpec) -> bool {
            spec.switch.is_none_or(|m| enabled.enabled(m))
                && spec.requires.iter().all(|d| available(enabled, d.spec()))
        }
        if !available(enabled, spec) {
            return Err(ModuleError::Disabled);
        }
        if !spec.permissions.contains(&permission) {
            return Err(ModuleError::Denied);
        }
        self.join((spec.id.clone(), scope), spec.activation, retry)
    }
    fn join(
        &self,
        key: Key,
        reason: Activation,
        retry: bool,
    ) -> Result<(ModuleHandle, bool), ModuleError> {
        let mut store = self.0.borrow_mut();
        store
            .retiring
            .retain(|_, (work, _)| work.load(Ordering::Acquire) > 0);
        if store.retiring.contains_key(&key) {
            return Err(ModuleError::Releasing);
        }
        if let Some(active) = store.slots.get(&key).and_then(Weak::upgrade) {
            if active.revoked.load(Ordering::Acquire) {
                return Err(ModuleError::Releasing);
            }
            return Ok((ModuleHandle(active), false));
        }
        if retry {
            store.errors.remove(&key);
        } else if let Some(e) = store.errors.get(&key) {
            return Err(ModuleError::Failed(e.clone()));
        }
        store.generation = store.generation.wrapping_add(1);
        let instance = Rc::new(Instance {
            owner: Rc::downgrade(&self.0),
            key: key.clone(),
            generation: store.generation,
            ready: Cell::new(false),
            revoked: Arc::default(),
            resources: Cell::default(),
            reason,
            next: Cell::default(),
            work: OnceCell::new(),
            callbacks: RefCell::default(),
        });
        store.slots.insert(key, Rc::downgrade(&instance));
        Ok((ModuleHandle(instance), true))
    }
    /// 用户主动查询时才分配诊断数据。
    pub fn diagnostics(&self, builtin_version: &str) -> Vec<Diagnostic> {
        let mut store = self.0.borrow_mut();
        store
            .retiring
            .retain(|_, (work, _)| work.load(Ordering::Acquire) > 0);
        let version = |id: &ModuleId| {
            store
                .packages
                .get(id)
                .map_or_else(|| builtin_version.into(), |(_, v, _)| v.clone())
        };
        let mut result = Vec::new();
        for ((id, scope), slot) in &store.slots {
            if let Some(active) = slot.upgrade() {
                let h = ModuleHandle(active);
                result.push(Diagnostic {
                    id: id.clone(),
                    scope: *scope,
                    phase: h.phase(),
                    reason: h.0.reason,
                    resources: h.0.resources.get() + h.in_flight(),
                    error: None,
                    version: version(id),
                });
            }
        }
        for ((id, scope), (work, reason)) in &store.retiring {
            let resources = work.load(Ordering::Acquire);
            if resources != 0 {
                result.push(Diagnostic {
                    id: id.clone(),
                    scope: *scope,
                    phase: Phase::Releasing,
                    reason: *reason,
                    resources,
                    error: None,
                    version: version(id),
                });
            }
        }
        for (key @ (id, scope), error) in &store.errors {
            if store.slots.contains_key(key) || store.retiring.contains_key(key) {
                continue;
            }
            let reason = Builtin::ALL
                .iter()
                .find(|b| b.spec().id == *id)
                .map_or(Activation::Enabled, |b| b.spec().activation);
            result.push(Diagnostic {
                id: id.clone(),
                scope: *scope,
                phase: Phase::Failed,
                resources: 0,
                error: Some(error.clone()),
                reason,
                version: version(id),
            });
        }
        result
    }
}

#[cfg(test)]
mod tests;

impl inlay_modules::TaskLease for Cleanup {}
impl inlay_modules::TaskScope for ModuleHandle {
    fn begin(&self, cancel: Box<dyn FnOnce()>) -> Option<Box<dyn inlay_modules::TaskLease>> {
        Some(Box::new(self.on_release(cancel).ok()?))
    }
}
