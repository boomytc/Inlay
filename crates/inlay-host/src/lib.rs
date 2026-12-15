//! 界面线程上的模块宿主。每个模块与作用域只建立一个实例，宿主只持弱引用。
//! 后台工作只携带可取消的任务代号，不延长模块寿命。
use inlay_modules::{Activation, Builtin, ModuleId, ModuleSpec, Modules, Permission, Scope};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// 激活或注册失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleError {
    /// 用户已关闭。
    Disabled,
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
    errors: HashMap<Key, String>,
    packages: BTreeMap<ModuleId, (ModuleSpec, String)>,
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
}
impl Drop for Instance {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release);
        if let Some(store) = self.owner.upgrade() {
            let mut store = store.borrow_mut();
            if store
                .slots
                .get(&self.key)
                .is_some_and(|w| std::ptr::eq(w.as_ptr(), self))
            {
                store.slots.remove(&self.key);
            }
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
            Phase::Released
        } else if self.0.ready.get() {
            Phase::Running
        } else {
            Phase::Starting
        }
    }
    /// 终止本代的所有回调，并记录错误。
    pub fn fail(&self, reason: String) {
        if self.phase() == Phase::Released {
            return;
        }
        if let Some(store) = self.0.owner.upgrade() {
            let mut store = store.borrow_mut();
            store.slots.remove(&self.0.key);
            store.errors.insert(self.0.key.clone(), reason);
        }
        self.0.revoked.store(true, Ordering::Release);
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
    /// 把资源和相应清理操作绑定到使用者。
    pub fn own<T>(&self, value: T, cleanup: fn(&mut T)) -> ResourceLease<T> {
        self.0.resources.set(self.0.resources.get() + 1);
        ResourceLease {
            owner: self.clone(),
            value,
            cleanup,
        }
    }
}
/// 带资源计数的所有权。先释放资源，再退出模块。
#[derive(Debug)]
pub struct ResourceLease<T> {
    value: T,
    owner: ModuleHandle,
    cleanup: fn(&mut T),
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
        let count = &self.owner.0.resources;
        count.set(count.get() - 1);
    }
}

impl Host {
    /// 用户在设置中禁用、卸载或替换了实例。
    pub fn revoke(&self, id: &ModuleId, scope: Scope) {
        let key = (id.clone(), scope);
        let mut store = self.0.borrow_mut();
        store.errors.remove(&key);
        if let Some(inst) = store.slots.remove(&key).and_then(|w| w.upgrade()) {
            inst.revoked.store(true, Ordering::Release);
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
        let mut next = BTreeMap::new();
        for (spec, version) in items {
            let id = spec.id.clone();
            let Some(safe) = ModuleSpec::extension(id.as_str(), spec.capabilities.into_owned())
            else {
                return Err(ModuleError::Denied);
            };
            if next.insert(id.clone(), (safe, version)).is_some() {
                return Err(ModuleError::Invalid(id.as_str().into()));
            }
        }
        let old = std::mem::replace(&mut self.0.borrow_mut().packages, next);
        for (id, (spec, version)) in old {
            if !self
                .0
                .borrow()
                .packages
                .get(&id)
                .is_some_and(|(s, v)| *v == version && s.capabilities == spec.capabilities)
            {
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
        if spec.switch.is_some_and(|m| !enabled.enabled(m)) {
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
        if let Some(active) = store.slots.get(&key).and_then(Weak::upgrade) {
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
        });
        store.slots.insert(key, Rc::downgrade(&instance));
        Ok((ModuleHandle(instance), true))
    }
    /// 用户主动查询时才分配诊断数据。
    pub fn diagnostics(&self, builtin_version: &str) -> Vec<Diagnostic> {
        let store = self.0.borrow();
        let version = |id: &ModuleId| {
            store
                .packages
                .get(id)
                .map_or_else(|| builtin_version.into(), |(_, v)| v.clone())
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
                    resources: h.0.resources.get(),
                    error: None,
                    version: version(id),
                });
            }
        }
        for ((id, scope), error) in &store.errors {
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
