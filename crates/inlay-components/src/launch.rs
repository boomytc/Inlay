//! 按需组件启动事务。未向组件发送业务请求前，首选版本失败可使用仍获授权的本地版本。
//! 一旦返回会话，后续调用没有安装地址或重启路径。

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::artifact::{Source, store};
use crate::catalog::Release;
use crate::{Artifact, Cache, Catalog, Delivery, FetchError, Process, protocol};

/// 由宿主为一次激活提供的资源。空通道表示只允许使用本机副本。
pub struct Activation<'a> {
    /// 用户选定或随安装包提供的只读制品目录。
    pub installed: &'a [PathBuf],
    /// 受信应用内置的渠道，格式沿用远端服务的更新通道。
    pub channels: &'static str,
    /// 整次获取与启动（含回退）的时间上限。下载器需遵守传入的剩余时限和取消信号。
    pub timeout: Duration,
    /// 由任务或模块退出触发。
    pub cancelled: &'a AtomicBool,
}

/// 启动失败发生在哪一步。没有请求会被自动重放。
#[derive(Debug)]
pub enum LaunchError<E> {
    /// 安装目录、缓存和允许的下载渠道都未能提供合规制品。
    Fetch(FetchError<E>),
    /// 生成私有执行副本或创建进程失败。
    Install(io::Error),
    /// 进程没有按清单声明完成握手。
    Handshake(protocol::Error),
    /// 已取消，停止查找其他版本。
    Cancelled,
    /// 已达到整体时限。
    Timeout,
}

/// 持有成功启动的连接和私有执行副本。字段顺序确保先回收服务进程，再删除副本。
pub struct Connected<E> {
    session: protocol::Session,
    _stage: tempfile::TempDir,
    version: String,
    /// 回退到兼容版本时保留首选版本和失败原因，供宿主展示恢复操作。
    pub fallback: Option<(String, LaunchError<E>)>,
    /// 已握手但无法更新磁盘缓存时保留错误。下次启动仍需重新验证制品。
    pub cache_error: Option<io::Error>,
}

impl<E> Connected<E> {
    /// 已安装且通过握手的组件版本。
    pub fn version(&self) -> &str {
        &self.version
    }
    /// 最终选定的通信协议版本。
    pub fn protocol_version(&self) -> u32 {
        self.session.version()
    }

    /// 在同一个进程中提交一次请求，取消、超时或失联后不会启动其他版本。
    ///
    /// # Errors
    /// 同 [`protocol::Session::call`]。
    pub fn call(
        &mut self,
        payload: Vec<u8>,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<Vec<u8>, protocol::Error> {
        self.session.call(payload, timeout, cancelled)
    }
}

impl Activation<'_> {
    fn left<E>(&self, deadline: Instant) -> Result<Duration, LaunchError<E>> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(LaunchError::Cancelled);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(LaunchError::Timeout);
        }
        Ok(left)
    }
}

impl Cache {
    /// 验证、启动并协商通用协议，仅接受由 [`Catalog`] 选择的目标。
    /// 首选版本可下载。若其安装或握手失败，最多再启动一次本机已有的兼容制品。
    /// 下载器接收渠道地址、预期字节数、剩余时限和取消信号。
    ///
    /// # Errors
    /// 取消或达到时限时立即结束。若无可用回退版本，报告首选版本的失败原因。
    pub fn connect<E>(
        &self,
        catalog: &Catalog,
        activation: Activation,
        mut fetch: impl FnMut(&str, u64, Duration, &AtomicBool) -> Result<Vec<u8>, E>,
    ) -> Result<Connected<E>, LaunchError<E>> {
        let deadline = Instant::now()
            .checked_add(activation.timeout)
            .ok_or(LaunchError::Timeout)?;
        let mut first = None;
        for release in &catalog.releases {
            activation.left(deadline)?;
            let item = &release.item;
            let urls = if first.is_none() && item.component.delivery == Delivery::OnDemand {
                item.urls(activation.channels)
            } else {
                Vec::new()
            };
            let obtained = self.obtain(item, activation.installed, &urls, |url, size| {
                let left = activation.left(deadline)?;
                fetch(url, size, left, activation.cancelled)
                    .map_err(|e| LaunchError::Fetch(FetchError::Download(e)))
            });
            activation.left(deadline)?;
            let result = match obtained {
                Ok((bytes, source)) => self.launch(release, &activation, deadline, &bytes, source),
                Err(FetchError::Unavailable) if first.is_some() => continue,
                Err(FetchError::Unavailable) => Err(LaunchError::Fetch(FetchError::Unavailable)),
                Err(FetchError::Invalid) => Err(LaunchError::Fetch(FetchError::Invalid)),
                Err(FetchError::Download(error)) => Err(error),
            };
            match result {
                Ok(mut active) => {
                    active.fallback = first;
                    return Ok(active);
                }
                Err(why @ (LaunchError::Cancelled | LaunchError::Timeout)) => return Err(why),
                Err(why) if first.is_none() => {
                    first = Some((item.component.version.to_owned(), why));
                }
                Err(_) => break,
            }
        }
        Err(first.map_or(
            LaunchError::Fetch(FetchError::Unavailable),
            |(_, reason)| reason,
        ))
    }

    fn launch<E>(
        &self,
        release: &Release,
        activation: &Activation,
        deadline: Instant,
        bytes: &[u8],
        source: Source,
    ) -> Result<Connected<E>, LaunchError<E>> {
        let item = &release.item;
        let (stage, mut command) = self.stage(item, bytes).map_err(LaunchError::Install)?;
        activation.left(deadline)?;
        let process = Process::spawn(&mut command).map_err(LaunchError::Install)?;
        let timeout = activation.left(deadline)?;
        let session = protocol::Session::connect_cancellable(
            process,
            release.required,
            timeout,
            activation.cancelled,
        )
        .map_err(|e| match e {
            protocol::Error::Cancelled => LaunchError::Cancelled,
            protocol::Error::Timeout => LaunchError::Timeout,
            other => LaunchError::Handshake(other),
        })?;
        activation.left(deadline)?;
        // 握手之前不改已安装的内容。每次重启仍只从当前清单取得授权和摘要。
        let cache_error = if source == Source::Cache || item.component.delivery == Delivery::Bundled
        {
            None
        } else {
            self.path(item).and_then(|path| store(&path, bytes).err())
        };
        activation.left(deadline)?;
        Ok(Connected {
            session,
            _stage: stage,
            version: item.component.version.to_owned(),
            fallback: None,
            cache_error,
        })
    }

    fn stage(&self, item: &Artifact, bytes: &[u8]) -> io::Result<(tempfile::TempDir, Command)> {
        // 从核验完成的字节生成一次性副本，不直接执行离线目录或可变缓存里的文件。
        let mut private = tempfile::Builder::new();
        private.prefix("inlay-component-");
        #[cfg(unix)]
        private.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));

        // 缓存只读或空间不足时仍可离线启动。两个目录都只接收同一份已核验字节。
        if item.component.delivery == Delivery::OnDemand
            && let Some(cache) = self.path(item)
            && let Some(parent) = cache.parent()
            && let Ok(staged) = fs::create_dir_all(parent)
                .and_then(|()| private.tempdir_in(parent))
                .and_then(|dir| Self::executable(dir, item, bytes))
        {
            return Ok(staged);
        }
        Self::executable(private.tempdir()?, item, bytes)
    }

    fn executable(
        stage: tempfile::TempDir,
        item: &Artifact,
        bytes: &[u8],
    ) -> io::Result<(tempfile::TempDir, Command)> {
        let root = std::path::absolute(stage.path())?;
        let path = root.join(format!(
            "{}-{}{}",
            item.component.name,
            item.component.version,
            std::env::consts::EXE_SUFFIX
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.write_all(bytes)?;
        #[cfg(unix)]
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o500))?;
        file.sync_all()?;
        drop(file);
        let mut command = Command::new(path);
        command.current_dir(&root).env_clear();
        for key in ["TMPDIR", "TMP", "TEMP"] {
            command.env(key, &root);
        }
        #[cfg(windows)]
        if let Some(os) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", os);
        }
        Ok((stage, command))
    }
}
