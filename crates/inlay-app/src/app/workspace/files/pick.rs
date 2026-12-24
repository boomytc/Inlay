//! 系统文件对话框的选择类型。

use super::*;
use crate::app::settings::{EXPORTED_SETTINGS, SETTINGS_EXTENSIONS};

/// 系统文件对话框的用途。
#[derive(Debug, Clone)]
pub enum Pick {
    /// 可选择文件和目录（`⌘O`）。
    Open,
    /// 只能选择目录。
    OpenFolder,
    /// 只能选择目录，从参数指定的目录开始。
    FolderOf(PathBuf),
    /// 选择目录，初始位置是参数指定的 WSL 发行版的根目录。
    WslFolder(#[cfg_attr(not(windows), allow(dead_code))] String),
    /// 面板返回时仍按发起时的选择保存。原样保存跳过目标文件的整理规则。
    SaveAs { id: DocumentId, as_is: bool },
    /// 新建工作树对话框「位置」右端的目录按钮：选工作树放在哪个目录下面。
    WorktreeFolder,
    /// 选择要加为附加目录的目录。
    AddFolder,
    /// 从本机目录安装扩展。
    InstallExtension,
    /// 连接远端主机对话框中密钥文件右端的按钮：选密钥文件，从 `~/.ssh` 开始。
    KeyFile,
    /// 远端文件树的「下载…」：选本机的目录，把参数中的各项下载到那里。
    Download(Vec<PathBuf>),
    /// 「将项目另存为…」：选项目文件的保存位置。
    SaveProject,
    /// 「打开项目…」：只能选项目文件（见 [`inlay_config::PROJECT_EXTENSIONS`]）。
    OpenProject,
    /// 「导出设置…」：选导出文件的保存位置。
    ExportSettings,
    /// 「导入设置…」：只能选 JSON 文件。
    ImportSettings,
    /// 导入 VS Code 的 JSON 或 JSONC 主题文件。
    ImportTheme,
}

impl Pick {
    /// 是否选目录；其余的选文件或保存的位置。
    #[cfg(all(unix, not(target_os = "macos")))]
    pub(in crate::app) fn chooses_folder(&self) -> bool {
        matches!(
            self,
            Pick::OpenFolder
                | Pick::FolderOf(_)
                | Pick::WslFolder(_)
                | Pick::WorktreeFolder
                | Pick::InstallExtension
                | Pick::AddFolder
                | Pick::Download(_)
        )
    }
}

impl App {
    /// 返回活动本地文件的父目录，作为选择目录面板的初始位置。
    pub(in crate::app) fn search_folder_start(&self) -> Option<&Path> {
        let path = self.editor.active()?.path.as_deref()?;
        if inlay_backend::is_remote(path) {
            return None;
        }
        path.parent()
    }

    /// 弹出选择目录的面板，打开在文件中查找的范围；当前是本地文件时从其所在的目录开始。
    pub(in crate::app) fn pick_search_folder(&mut self) {
        let kind = self.search_folder_pick();
        self.pick(kind);
    }

    /// 选择搜索目录的面板种类。
    fn search_folder_pick(&self) -> Pick {
        self.search_folder_start()
            .map_or(Pick::OpenFolder, |dir| Pick::FolderOf(dir.to_path_buf()))
    }

    /// 弹出系统的打开或另存为面板，选择完成后经事件循环回到 `on_picked`。
    ///
    /// macOS 上是系统的面板；Windows 上是系统的文件对话框；其他 Unix 平台通过 XDG 桌面门户由
    /// 桌面环境显示面板（`portal.rs`），门户不可用时说明原因（`App::pick_failed`）。
    pub(in crate::app) fn pick(&mut self, kind: Pick) {
        let Some(proxy) = self.link.proxy.clone() else {
            #[cfg(test)]
            {
                self.window.pending_pick = Some(kind);
            }
            return;
        };
        // 另存为：默认使用原来的名字，从原来所在的目录开始；新文件的名字带上所用语言的扩展名，
        // 从已打开的目录开始。
        let (name, dir) = match &kind {
            Pick::SaveAs { id, .. } => {
                let doc = self.editor.document(*id);
                let name = self.save_name(*id);
                let dir = doc
                    .and_then(|d| d.path.as_ref()?.parent().map(Path::to_path_buf))
                    .or_else(|| self.editor.root().map(Path::to_path_buf));
                (name, dir)
            }
            Pick::FolderOf(dir) => (String::new(), Some(dir.clone())),
            Pick::KeyFile => (String::new(), crate::app::remote::key_dir()),
            Pick::SaveProject => self.project_save_place(),
            Pick::ExportSettings => (EXPORTED_SETTINGS.to_owned(), None),
            Pick::Open
            | Pick::OpenFolder
            | Pick::WslFolder(_)
            | Pick::WorktreeFolder
            | Pick::InstallExtension
            | Pick::AddFolder
            | Pick::OpenProject
            | Pick::ImportSettings
            | Pick::ImportTheme
            | Pick::Download(_) => (String::new(), None),
        };

        #[cfg(target_os = "macos")]
        {
            use crate::macos::{Panel, show_panel};

            let Some(window) = self.window.handle.clone() else {
                return;
            };
            let panel = match &kind {
                Pick::Open | Pick::KeyFile => Panel::Open {
                    files: true,
                    dir: dir.as_deref(),
                    types: &[],
                },
                Pick::OpenProject => Panel::Open {
                    files: true,
                    dir: None,
                    types: inlay_config::PROJECT_EXTENSIONS,
                },
                Pick::ImportTheme | Pick::ImportSettings => Panel::Open {
                    files: true,
                    dir: None,
                    types: SETTINGS_EXTENSIONS,
                },
                Pick::OpenFolder
                | Pick::FolderOf(_)
                | Pick::WslFolder(_)
                | Pick::WorktreeFolder
                | Pick::InstallExtension
                | Pick::AddFolder
                | Pick::Download(_) => Panel::Open {
                    files: false,
                    dir: dir.as_deref(),
                    types: &[],
                },
                Pick::SaveAs { .. } | Pick::SaveProject | Pick::ExportSettings => Panel::Save {
                    name: &name,
                    dir: dir.as_deref(),
                },
            };

            let unshown = kind.clone();
            let shown = show_panel(&window, panel, move |path| {
                let _ = proxy.send_event(UserEvent::Picked(kind.clone(), path));
            });
            // 没有弹出时按取消处理：关闭流程里等这次另存为的部分随之放弃，不一直等下去。
            if !self.dialog_shown(shown) {
                self.on_picked(unshown, None);
            }
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use crate::portal::Choose;
            // 门户的面板只能选文件或者只能选目录：「打开…」选文件，目录从「打开目录…」选。
            let (choose, title) = match &kind {
                Pick::Open => {
                    let choose = Choose::Open {
                        directory: false,
                        dir: None,
                        types: None,
                    };
                    (choose, t!("cmd-open-file"))
                }
                Pick::OpenProject => {
                    let choose = Choose::Open {
                        directory: false,
                        dir: None,
                        types: Some((
                            t!("workspace-project-files"),
                            inlay_config::PROJECT_EXTENSIONS,
                        )),
                    };
                    (choose, t!("cmd-open-project"))
                }
                Pick::ImportTheme | Pick::ImportSettings => {
                    let (title, filter) = if matches!(kind, Pick::ImportTheme) {
                        (t!("theme-import-file"), t!("theme-import-files"))
                    } else {
                        (t!("cmd-import-settings"), t!("settings-files"))
                    };
                    let choose = Choose::Open {
                        directory: false,
                        dir: None,
                        types: Some((filter, SETTINGS_EXTENSIONS)),
                    };
                    (choose, title)
                }
                Pick::KeyFile => {
                    let choose = Choose::Open {
                        directory: false,
                        dir: dir.as_deref(),
                        types: None,
                    };
                    (choose, t!("workspace-remote-dialog-key-choose"))
                }
                Pick::OpenFolder
                | Pick::FolderOf(_)
                | Pick::WslFolder(_)
                | Pick::WorktreeFolder
                | Pick::InstallExtension
                | Pick::AddFolder => {
                    let choose = Choose::Open {
                        directory: true,
                        dir: dir.as_deref(),
                        types: None,
                    };
                    (choose, t!("cmd-open-folder"))
                }
                Pick::Download(_) => {
                    let choose = Choose::Open {
                        directory: true,
                        dir: None,
                        types: None,
                    };
                    (choose, t!("menu-download"))
                }
                Pick::SaveAs { .. } => (
                    Choose::Save {
                        name: &name,
                        dir: dir.as_deref(),
                    },
                    t!("cmd-save-as"),
                ),
                Pick::SaveProject => (
                    Choose::Save {
                        name: &name,
                        dir: dir.as_deref(),
                    },
                    t!("cmd-save-project-as"),
                ),
                Pick::ExportSettings => (
                    Choose::Save {
                        name: &name,
                        dir: dir.as_deref(),
                    },
                    t!("cmd-export-settings"),
                ),
            };
            // 面板的标题不带省略号。
            let title = title.trim_end_matches('…');
            crate::portal::choose(choose, title, move |result| {
                let event = match result {
                    Ok(path) => UserEvent::Picked(kind, path),
                    Err(error) => UserEvent::PickFailed(kind, error),
                };
                let _ = proxy.send_event(event);
            });
        }

        #[cfg(windows)]
        {
            // 系统的对话框只能选文件或者只能选目录：「打开…」选文件，目录从「打开目录…」选。
            let title = match &kind {
                Pick::Open => t!("cmd-open-file"),
                Pick::OpenProject => t!("cmd-open-project"),
                Pick::KeyFile => t!("workspace-remote-dialog-key-choose"),
                Pick::OpenFolder | Pick::FolderOf(_) | Pick::WorktreeFolder => {
                    t!("cmd-open-folder")
                }
                Pick::AddFolder => t!("cmd-add-folder"),
                Pick::InstallExtension => t!("settings-extensions-install"),
                Pick::WslFolder(_) => t!("cmd-open-wsl-folder"),
                Pick::SaveAs { .. } => t!("cmd-save-as"),
                Pick::SaveProject => t!("cmd-save-project-as"),
                Pick::ExportSettings => t!("cmd-export-settings"),
                Pick::ImportTheme => t!("theme-import-file"),
                Pick::ImportSettings => t!("cmd-import-settings"),
                Pick::Download(_) => t!("menu-download"),
            };
            // 对话框的标题不带省略号；打开期间窗口不响应（`DialogOwner`）。
            let mut dialog = rfd::FileDialog::new().set_title(title.trim_end_matches('…'));
            let main = (self.window.handle.as_deref()).and_then(crate::windows::MainWindow::of);
            if let Some(dir) = &dir {
                dialog = dialog.set_directory(dir);
            }
            if matches!(kind, Pick::OpenProject) {
                let name = t!("workspace-project-files");
                dialog = dialog.add_filter(name, inlay_config::PROJECT_EXTENSIONS);
            }
            if matches!(kind, Pick::ImportSettings | Pick::ImportTheme) {
                let filter = if matches!(kind, Pick::ImportTheme) {
                    t!("theme-import-files")
                } else {
                    t!("settings-files")
                };
                dialog = dialog.add_filter(filter, SETTINGS_EXTENSIONS);
            }
            // 对话框有自己的消息循环，在后台线程上等待关闭，事件循环正常运行。
            std::thread::spawn(move || {
                // 从发行版内用户的主目录开始，查不到时从根目录开始。查询可能要等发行版启动，
                // 不在界面线程上进行。
                if let Pick::WslFolder(distro) = &kind {
                    let root = inlay_platform::wsl::distro_root(distro);
                    let home = inlay_platform::wsl::home_dir(&root);
                    dialog = dialog.set_directory(home.unwrap_or(root));
                }
                let owner = main.and_then(crate::windows::DialogOwner::new);
                if let Some(owner) = &owner {
                    dialog = dialog.set_parent(owner);
                }
                let path = match &kind {
                    Pick::Open
                    | Pick::KeyFile
                    | Pick::OpenProject
                    | Pick::ImportTheme
                    | Pick::ImportSettings => dialog.pick_file(),
                    Pick::OpenFolder
                    | Pick::FolderOf(_)
                    | Pick::WslFolder(_)
                    | Pick::WorktreeFolder
                    | Pick::InstallExtension
                    | Pick::AddFolder
                    | Pick::Download(_) => dialog.pick_folder(),
                    Pick::SaveAs { .. } | Pick::SaveProject | Pick::ExportSettings => {
                        dialog.set_file_name(&name).save_file()
                    }
                };
                drop(owner);
                let _ = proxy.send_event(UserEvent::Picked(kind, path));
            });
        }

        #[cfg(not(any(unix, windows)))]
        {
            let _ = (kind, name, dir, proxy);
            self.flash(t!("workspace-drop-to-open"));
        }
    }

    /// 选择面板打不开：选目录时改在应用内的面板中选；其余按取消处理，并说明原因，没有门户
    /// （`error` 为 `None`）时说明替代的办法。
    #[cfg(all(unix, not(target_os = "macos")))]
    pub(in crate::app) fn pick_failed(&mut self, kind: Pick, error: Option<&str>) {
        // 选目录时系统的面板不可用：在应用内的面板中选（见 `App::browse_local_folders`）。
        if error.is_none() && kind.chooses_folder() {
            self.browse_local_folders(kind);
            return;
        }
        self.on_picked(kind, None);
        self.notify(
            NoticeKind::Error,
            match error {
                Some(error) => t!("workspace-picker-failed", error = error),
                None => t!("workspace-picker-unavailable").to_owned(),
            },
        );
    }

    #[cfg(test)]
    pub(in crate::app) fn answer_pick(&mut self, path: Option<PathBuf>) {
        let kind = self
            .window
            .pending_pick
            .take()
            .expect("尚未发起系统文件选择");
        self.on_picked(kind, path);
    }

    /// 处理系统面板的选择结果：`path` 为选中的路径，用户取消时为 `None`。
    pub(in crate::app) fn on_picked(&mut self, kind: Pick, path: Option<PathBuf>) {
        // 关闭流程中的「保存」在等待这次另存为：保存成功后继续处理剩下的文档；
        // 取消或保存失败时放弃整个关闭。
        let continuation = match kind {
            Pick::SaveAs { .. } => self.closing.continuation.take(),
            Pick::Open
            | Pick::OpenFolder
            | Pick::FolderOf(_)
            | Pick::WslFolder(_)
            | Pick::WorktreeFolder
            | Pick::InstallExtension
            | Pick::AddFolder
            | Pick::KeyFile
            | Pick::Download(_)
            | Pick::SaveProject
            | Pick::OpenProject
            | Pick::ExportSettings
            | Pick::ImportTheme
            | Pick::ImportSettings => None,
        };

        let Some(path) = path else { return };

        match kind {
            Pick::Open => self.open_from_outside(&path),
            Pick::OpenFolder | Pick::FolderOf(_) | Pick::WslFolder(_) => self.open_path(&path),
            Pick::WorktreeFolder => self.worktree_folder_picked(path),
            Pick::AddFolder => self.add_folder(&path),
            Pick::InstallExtension => self.prepare_extension(path),
            Pick::KeyFile => self.key_file_picked(&path),
            Pick::Download(paths) => self.download(paths, path),
            Pick::SaveProject => self.save_project_as(path),
            Pick::OpenProject => self.open_from_outside(&path),
            Pick::ExportSettings => self.export_settings(&path),
            Pick::ImportTheme => self.preview_theme_import(&path, None),
            Pick::ImportSettings => self.import_settings(&path),
            Pick::SaveAs { id, as_is } => {
                if self.save_picked(id, path, as_is)
                    && let Some(prompt) = continuation
                {
                    self.save_then_close(prompt);
                }
            }
        }

        self.request_redraw();
    }
}
