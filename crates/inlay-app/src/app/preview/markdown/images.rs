//! Markdown 预览中的图片：后台读取与解码、按显示大小绘制，以及释放屏幕之外的图片数据。

use super::*;

impl App {
    /// 联网权限变更立即使所有窗格中的未完成请求失效。
    pub(in crate::app) fn refresh_markdown_images(&mut self) {
        self.preview.markdown.forget_images();
        for pane in self.parked_previews_mut() {
            pane.markdown.forget_images();
        }
    }

    fn preview_download(&mut self, path: &Path) -> Option<super::super::work::Work> {
        if !self.preview_access().network {
            return None;
        }
        let session = self.preview.session.as_ref()?;
        let (doc, module, window) = session.key;
        let (owner, _) = self
            .link
            .shared
            .modules
            .acquire(
                self.settings_modules(),
                module,
                inlay_modules::Scope::Document(window, doc.0),
                inlay_modules::Capability::Preview,
                inlay_modules::Permission::Network,
            )
            .ok()?;
        if !owner.accepts(&session.handle.ticket(0), 0) {
            return None;
        }
        let (release, work) = session.work(self.link.proxy.clone(), || {})?;
        self.preview
            .markdown
            .downloads
            .insert(path.to_owned(), release);
        Some(work)
    }

    /// 请求图片 `path`（文件中写的地址为 `url`）：尚未读取时交给后台读取，网址的图片先下载。
    pub(crate) fn request_markdown_image(&mut self, path: &Path, url: &str) {
        if self.preview.markdown.notebook.is_some()
            || self.preview.markdown.images.contains_key(path)
        {
            return;
        }
        let md = &mut self.preview.markdown;
        md.images.insert(path.to_path_buf(), ImageSlot::Loading);
        md.urls.insert(path.to_path_buf(), url.to_owned());
        let (sender, proxy, path) = (
            md.results.sender(),
            self.link.proxy.clone(),
            path.to_path_buf(),
        );
        let epoch = md.images_version;
        let read = self.markdown_image_reader(&path, url);
        let load = move || {
            if sender
                .send(Done::Loaded(epoch, path, read().map(Arc::new)))
                .is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        };
        // 网络图片由 `curl` 下载，最长等待 `REMOTE_TIMEOUT`；
        // 在单独的线程上等待，不占用共用的线程池。
        if is_remote(url) {
            inlay_editor::background::spawn_blocking(load);
        } else {
            inlay_editor::background::spawn(load);
        }
    }

    /// 返回在后台线程上读取并解码图片 `path`（文件中写的地址为 `url`）的函数：文档内嵌的图片
    /// 取内嵌的数据，网址的图片先下载，其余从磁盘读取。
    pub(super) fn markdown_image_reader(
        &mut self,
        path: &Path,
        url: &str,
    ) -> impl FnOnce() -> Result<Picture, String> + Send + 'static {
        let doc = self.editor.active().and_then(|doc| doc.path.as_deref());
        let authorized = self
            .preview_access()
            .image(
                doc,
                url,
                self.preview.markdown.notebook.as_deref(),
                &self.preview.markdown.embedded,
            )
            .as_deref()
            == Some(path);
        let path = path.to_path_buf();
        let remote = is_remote(url).then(|| url.to_owned());
        let md = &self.preview.markdown;
        let embedded = md.embedded.get(&path).cloned();
        let notebook = md
            .notebook
            .as_ref()
            .map(|reader| reader.images.get(url).cloned());
        let job = (authorized && remote.is_some() && embedded.is_none() && notebook.is_none())
            .then(|| self.preview_download(&path))
            .flatten();
        move || {
            if !authorized {
                return Err(t!("preview-notebook-image").to_string());
            }
            if let Some(attachment) = notebook {
                let bytes = attachment
                    .and_then(|img| img.bytes())
                    .ok_or_else(|| t!("preview-notebook-image").to_string())?;
                return image::load_bytes(&bytes);
            }
            match (&remote, embedded) {
                (_, Some(bytes)) if image::is_svg(&path) => std::str::from_utf8(&bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|text| svg::load(text, None, Some(system_glyphs()))),
                (_, Some(bytes)) => image::load_bytes(&bytes),
                (Some(url), None) => {
                    let job = job.ok_or_else(String::new)?;
                    download(url, &path, &job.cancel)?;
                    load_downloaded(&path)
                }
                (None, None) if image::is_svg(&path) => inlay_backend::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|text| svg::load(&text, path.parent(), Some(system_glyphs()))),
                (None, None) => image::load(&path),
            }
        }
    }

    /// 请求把图片 `path` 按 `size`（物理像素）绘制：已有该尺寸的像素时不提交。
    ///
    /// 每张图同一时刻只在后台绘制一个尺寸：拖动改变窗口大小时每帧尺寸都不同，正在绘制时不提交，
    /// 当前尺寸完成后界面重绘，届时仍缺的尺寸再提交。解码后的图片已经释放时
    /// （见 [`Self::release_markdown_images`]）先重新读取。
    pub(crate) fn request_markdown_pixels(&mut self, path: &Path, size: (u32, u32)) {
        let Some(ImageSlot::Ready {
            picture,
            pixels,
            drawing,
            ..
        }) = self.preview.markdown.images.get_mut(path)
        else {
            return;
        };
        if pixels.iter().any(|p| (p.width, p.height) == size) || !drawing.is_empty() {
            return;
        }
        let size = if let Some(reader) = &mut self.preview.markdown.notebook {
            let Some(reserved) = reader.reserve(&self.link.shared, path, size) else {
                return;
            };
            pixels.clear();
            reserved
        } else {
            size
        };
        drawing.push(size);
        let picture = picture.clone();
        let url = self.preview.markdown.urls.get(path).cloned();
        let reread = picture.is_none().then(|| {
            let url = url.as_deref().unwrap_or_default();
            (is_remote(url), self.markdown_image_reader(path, url))
        });
        let (sender, proxy, path) = (
            self.preview.markdown.results.sender(),
            self.link.proxy.clone(),
            path.to_path_buf(),
        );
        let remote = reread.as_ref().is_some_and(|(remote, _)| *remote);
        let epoch = self.preview.markdown.images_version;
        let draw = move || {
            let picture = match (picture, reread) {
                (Some(picture), _) => Ok(picture),
                (None, Some((_, read))) => read().map(Arc::new),
                (None, None) => Err(String::new()),
            };
            let done = match picture {
                Ok(picture) => Done::Drawn(epoch, path, Arc::new(picture.render(size.0, size.1))),
                Err(_) => Done::Undrawn(epoch, path, size),
            };
            if sender.send(done).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::ImageReady);
            }
        };
        // 重新读取网址的图片可能要再次下载，与首次读取相同，在单独的线程上等待。
        if remote {
            inlay_editor::background::spawn_blocking(draw);
        } else {
            inlay_editor::background::spawn(draw);
        }
    }

    /// 释放这一帧没有用到的图片数据：`shown` 是这一帧绘制范围内的图片，`wanted` 是其中还缺
    /// 显示大小的像素、已请求绘制的图片。
    ///
    /// 排版只需要图片的宽高，绘制只需要显示大小的像素。不在绘制范围内的图片释放像素和解码后
    /// 的图片；在绘制范围内、像素已经齐全的图片只释放解码后的图片。占用的内存因此只取决于
    /// 屏幕上的图片，与文档中图片的数量无关；图片再次进入绘制范围时重新读取。
    pub(crate) fn release_markdown_images(&mut self, shown: &[PathBuf], wanted: &[PathBuf]) {
        if self.preview.markdown.release_notebook_pixels(shown) {
            return;
        }
        for (path, slot) in &mut self.preview.markdown.images {
            let ImageSlot::Ready {
                picture,
                pixels,
                drawing,
                ..
            } = slot
            else {
                continue;
            };
            // 正在后台绘制的图片保持不变：绘制的结果仍然要采用。
            if !drawing.is_empty() {
                continue;
            }
            if !shown.contains(path) {
                pixels.clear();
                *picture = None;
            } else if !wanted.contains(path) {
                *picture = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_preview() -> App {
        let mut app = App::for_test(Default::default(), Default::default());
        app.new_file();
        app.use_language(inlay_syntax::by_id("markdown").unwrap());
        app.set_preview_mode(PreviewMode::Preview);
        app.sync_preview_session();
        app
    }

    #[test]
    fn turning_off_remote_images_cancels_all_panes_and_respects_explicit_preferences() {
        let mut app = active_preview();
        let path = Path::new("badge");
        assert!(app.preview_download(path).is_none());
        app.settings_toggle(crate::layout::Setting::RemoteImages);
        let first = app.preview_download(path).unwrap();
        app.split_editor(inlay_editor::panes::Axis::Row);
        app.sync_preview_session();
        let second = app.preview_download(path).unwrap();
        assert!(!first.cancel.is_cancelled() && !second.cancel.is_cancelled());
        let mut config = app.config.clone();
        config.markdown_remote_images = None;
        app.adopt_config(config);
        assert!(first.cancel.is_cancelled() && second.cancel.is_cancelled());
        assert!(app.preview_download(path).is_none());
    }

    #[test]
    fn switching_to_source_disconnects_late_results_and_waits_for_download_reaping() {
        let mut app = active_preview();
        let path = Path::new("badge");
        app.settings_toggle(crate::layout::Setting::RemoteImages);
        let job = app.preview_download(path).unwrap();
        let tx = app.preview.markdown.results.sender();
        app.set_preview_mode(PreviewMode::Source);
        app.sync_preview_session();
        assert!(job.cancel.is_cancelled());
        assert!(tx.send(Done::Undrawn(1, path.to_owned(), (4, 4))).is_err());
        assert!(!app.preview.markdown.results.opened());
        app.set_preview_mode(PreviewMode::Preview);
        app.sync_preview_session();
        assert!(app.preview.session.is_none());
        drop(job);
        app.sync_preview_session();
        assert!(app.preview.session.is_some());
    }
}
