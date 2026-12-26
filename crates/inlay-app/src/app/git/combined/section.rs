//! 合并差异视图的段区域定位、段切换执行以及鼠标/键盘交互转发。

use super::*;

impl App {
    /// 返回第 `i` 段媒体正文的完整矩形（不随视口裁切变形）及视口裁剪区域；不可见或折叠时返回 `None`。
    pub(crate) fn combined_media_full_rect(
        &self,
        starts: &[f64],
        i: usize,
    ) -> Option<(Rect, Rect)> {
        let section = self.combined_tab()?.sections.get(i)?;
        let (false, Body::Ready(view)) = (section.folded, &section.body) else {
            return None;
        };
        if !view.shows_visual_media() {
            return None;
        }
        let body = self.combined_parts().body;
        let lh = self.fonts.line_height;
        let start = starts[i] + self.combined_header_rows(i);
        let end = starts[i + 1];
        let scroll = self.combined_scroll();
        let top = body.y + ((start - scroll) * f64::from(lh)) as f32;
        let bottom = body.y + ((end - scroll) * f64::from(lh)) as f32;
        // 为右侧垂直滚动条保留命中宽，避免媒体右上角标签/静音按钮被滚动条截获；
        // `full.h` 保持媒体真实高度，折叠过渡期间仅收缩裁剪区，防止画面压扁变形。
        let width = (body.w - crate::theme::SCROLLBAR_HIT).max(0.0);
        let full_h = view
            .media
            .as_ref()
            .map_or((bottom - top).max(0.0), |m| m.combined_height_px());
        let full = Rect::new(body.x, top, width, full_h);
        let visible_band = Rect::new(body.x, top, width, (bottom - top).max(0.0));
        let clip = full.intersect(visible_band).intersect(body);
        (clip.h > 0.0 && clip.w > 0.0).then_some((full, clip))
    }

    /// 第 `i` 段的差异露出来的部分：（交给差异排版的区域，这一部分顶边在这一段差异里的位置）。
    ///
    /// 区域的顶上留出差异标题栏的高度（不绘制），其下与这一段露出来的显示行对齐；这一段折叠、
    /// 没有差异或完全看不见时为 `None`。
    pub(crate) fn combined_section_area(&self, i: usize) -> Option<(Rect, f64)> {
        let (area, pos, shown) = self.combined_section_frame(i)?;
        shown.then_some((area, pos))
    }

    /// 同 [`Self::combined_section_area`]，但这一段看不见时也给出位置：按整个正文区算，顶边
    /// 是视口顶边在这一段里的位置（可以在这一段之外）。按键、编辑的命令据此换入。
    pub(super) fn combined_section_frame(&self, i: usize) -> Option<(Rect, f64, bool)> {
        self.section_frame_in(&self.combined_starts(), i)
    }

    /// 同 [`Self::combined_section_frame`]，各段的位置 `starts` 已经算好（逐段查找时只算一次）。
    pub(super) fn section_frame_in(&self, starts: &[f64], i: usize) -> Option<(Rect, f64, bool)> {
        let section = self.combined_tab()?.sections.get(i)?;
        let (false, Body::Ready(_)) = (section.folded, &section.body) else {
            return None;
        };
        let body = self.combined_parts().body;
        let lh = self.fonts.line_height;
        let start = starts[i] + self.combined_header_rows(i);
        // 这一段的高度按各段的位置算：展开、折叠的过渡中比差异的总行数短。
        let end = starts[i + 1];
        let scroll = self.combined_scroll();
        let top = body.y + ((start - scroll) * f64::from(lh)) as f32;
        let bottom = body.y + ((end - scroll) * f64::from(lh)) as f32;
        let (from, to) = (top.max(body.y), bottom.min(body.bottom()));
        if to <= from {
            let pos = scroll - start;
            let area = Rect::new(body.x, body.y - DIFF_HEADER, body.w, body.h + DIFF_HEADER);
            return Some((area, pos, false));
        }
        let pos = f64::from((from - top) / lh);
        let area = Rect::new(body.x, from - DIFF_HEADER, body.w, to - from + DIFF_HEADER);
        Some((area, pos, true))
    }

    /// 把第 `i` 段的差异换进标签运行 `f`，再换回来：期间标签就是这一段的差异，编辑区是它露出
    /// 来的部分（看不见时是整个正文区），差异的部件取这一段上一帧画出的；`f` 照差异标签的规则
    /// 绘制、处理鼠标和按键。`f` 里滚动了多少，换回来以后整个标签跟着滚动多少。
    pub(crate) fn with_combined_section<T>(
        &mut self,
        i: usize,
        f: impl FnOnce(&mut App) -> T,
    ) -> Option<T> {
        self.rotate_section(i, true, f)
    }

    /// 绘制时把第 `i` 段换进标签（同 [`Self::with_combined_section`]），`f` 里对滚动位置的改动
    /// 不算：绘制时标签的滚动位置是平滑滚动中显示的位置，不能写回去。
    pub(crate) fn draw_combined_section<T>(
        &mut self,
        i: usize,
        f: impl FnOnce(&mut App) -> T,
    ) -> Option<T> {
        self.rotate_section(i, false, f)
    }

    /// 把第 `i` 段换进标签运行 `f`；`scrolls` 为真时 `f` 里滚动了多少，整个标签跟着滚动多少。
    fn rotate_section<T>(
        &mut self,
        i: usize,
        scrolls: bool,
        f: impl FnOnce(&mut App) -> T,
    ) -> Option<T> {
        let (area, pos, _) = self.combined_section_frame(i)?;
        let index = self.combined_index()?;
        let tab = self.git.combined.as_mut()?;
        if tab.inside.is_some() {
            return None;
        }
        let Body::Ready(mut view) = std::mem::replace(&mut tab.sections[i].body, Body::Waiting)
        else {
            return None;
        };
        tab.inside = Some(i);
        let section_hits = (tab.section_hits.iter())
            .find(|(at, _)| *at == i)
            .map(|(_, hits)| hits.clone())
            .unwrap_or_default();
        let hits = std::mem::replace(&mut self.hits.diff, section_hits);
        let doc = &mut self.editor.documents[index];
        // 独立差异以 new.path 作为可写能力。审阅期间只暴露 repo_path，供暂存和导航使用。
        let writable = view.new.path.take();
        doc.set_diff(Some(view));
        let mut scroll = pos;
        crate::app::scroll::swap_scroll_line(doc, &mut scroll);
        let editor = std::mem::replace(&mut self.layout.editor, area);
        // 段内的平滑滚动按段内的位置计，换回来以后按整个标签重新算。
        let glide = self.scroll.glide.take();
        let result = f(self);
        self.scroll.glide = glide;
        self.layout.editor = editor;
        self.hits.diff = hits;
        let doc = &mut self.editor.documents[index];
        crate::app::scroll::swap_scroll_line(doc, &mut scroll);
        let moved = scroll - pos;
        if let Some(tab) = self.git.combined.as_mut() {
            tab.inside = None;
            if let Some(mut view) = self.editor.documents[index].take_diff() {
                view.new.path = writable;
                tab.sections[i].body = Body::Ready(view);
            }
        }
        if scrolls && moved != 0.0 {
            let before = self.combined_scroll();
            self.set_combined_scroll(before + moved);
            self.glide_scroll(before);
        }
        Some(result)
    }

    /// 鼠标下那一段上一帧画出的差异部件 `target` 的位置（悬停提示用）。
    pub(crate) fn combined_hovered_hit(&self, target: DiffTarget) -> Option<Rect> {
        let tab = self.combined_tab().filter(|_| self.combined_active())?;
        let i = tab.hovered?;
        let (_, hits) = tab.section_hits.iter().find(|(at, _)| *at == i)?;
        hits.iter()
            .find(|(_, t)| *t == target)
            .map(|(rect, _)| *rect)
    }

    /// 鼠标在 `(x, y)` 时下面那一段上一帧画出的差异部件（行勾选框、展开按钮等）：悬停按它
    /// 显示，同差异标签。不在部件上时为 `None`。
    pub(in crate::app) fn combined_section_target(&self, x: f32, y: f32) -> Option<DiffTarget> {
        let i = self.combined_pointer_section(x, y)?;
        let tab = self.combined_tab()?;
        let (_, hits) = tab.section_hits.iter().find(|(at, _)| *at == i)?;
        hits.iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, target)| *target)
    }

    /// 鼠标在 `(x, y)` 时交给哪一段（见 [`Self::with_combined_section`]）：按着鼠标时是按下的
    /// 那一段，否则是鼠标下那一段的差异正文；在段头、工具栏上或不在正文里时为 `None`。
    pub(in crate::app) fn combined_pointer_section(&self, x: f32, y: f32) -> Option<usize> {
        if !self.combined_active() {
            return None;
        }
        let tab = self.combined_tab()?;
        if tab.pressed.is_some() {
            return tab.pressed;
        }
        let on_own = self
            .hits
            .combined
            .iter()
            .any(|(rect, _)| rect.contains(x, y));
        let body = self.combined_parts().body;
        if on_own || !body.contains(x, y) {
            return None;
        }
        // 按位置找到鼠标所在的那一段，再看是不是落在它的正文上。
        let starts = self.combined_starts();
        let row = self.combined_scroll() + f64::from((y - body.y) / self.fonts.line_height);
        let i = starts.partition_point(|&s| s <= row).checked_sub(1)?;
        let (area, _, shown) = self.section_frame_in(&starts, i)?;
        (shown && y >= area.y + DIFF_HEADER && y < area.bottom()).then_some(i)
    }

    /// 是否按着鼠标在某一段里拖动：松开之前移动都交给那一段。
    pub(in crate::app) fn combined_dragging(&self) -> bool {
        self.combined_tab().is_some_and(|t| t.pressed.is_some())
    }

    /// 正在按着鼠标拖选的合并差异段：所在的区域、差异，以及整页还能否上下滚动。
    pub(in crate::app) fn combined_drag_diff_view(&self) -> Option<crate::app::diff::DragView<'_>> {
        if !self.combined_active() {
            return None;
        }
        let tab = self.combined_tab()?;
        let i = tab.pressed?;
        let (area, pos, _) = self.combined_section_frame(i)?;
        let Body::Ready(view) = &tab.sections.get(i)?.body else {
            return None;
        };
        let page_scroll = self.combined_scroll();
        let page_max = self.max_scroll_line();
        let section_max = crate::layout::editor_max_scroll(
            view.scroll_rows(),
            (area.h - crate::app::diff::diff_top(view)).max(0.0),
            self.fonts.line_height,
        );
        Some(crate::app::diff::DragView {
            area,
            view,
            up: pos > 0.0 && page_scroll > 0.0,
            down: pos < section_max && page_scroll < page_max,
            scroll_x: self.editor.active()?.scroll_x,
        })
    }

    /// 按下鼠标：落在某一段的差异正文里时交给那一段，它成为当前段；返回是否交了出去。
    pub(in crate::app) fn combined_mouse_down(&mut self, button: MouseButton) -> bool {
        let (x, y) = self.pointer.mouse;
        let Some(i) = self.combined_pointer_section(x, y) else {
            return false;
        };
        if let Some(tab) = self.git.combined.as_mut() {
            tab.select_section(i);
            tab.pressed = Some(i);
        }
        self.with_combined_section(i, |app| app.on_mouse_down(button));
        true
    }

    /// 移动鼠标：按着时交给按下的那一段，否则交给鼠标下的那一段；返回是否交了出去。
    pub(in crate::app) fn combined_mouse_move(&mut self, x: f32, y: f32) -> bool {
        // 已经换进了某一段（交给它的移动又回到这里）：按差异处理，鼠标下的段不变。
        if !self.combined_active() {
            return false;
        }
        let section = self.combined_pointer_section(x, y);
        if let Some(tab) = self.git.combined.as_mut() {
            tab.hovered = section;
        }
        let Some(i) = section else {
            return false;
        };
        self.with_combined_section(i, |app| app.on_mouse_move(x, y));
        true
    }

    /// 松开鼠标：交给按下的那一段；返回是否交了出去。
    pub(in crate::app) fn combined_mouse_up(&mut self, button: MouseButton) -> bool {
        let pressed = (self.git.combined.as_mut()).and_then(|t| t.pressed.take());
        let Some(i) = pressed.filter(|_| self.combined_active()) else {
            return false;
        };
        self.with_combined_section(i, |app| app.on_mouse_up(button));
        true
    }

    /// 在当前段里运行 `f`（按键、编辑的命令）：没有当前段时为 `None`。
    pub(in crate::app) fn in_combined_current<T>(
        &mut self,
        f: impl FnOnce(&mut App) -> T,
    ) -> Option<T> {
        if !self.combined_active() {
            return None;
        }
        let i = self.combined_tab()?.current?;
        self.with_combined_section(i, f)
    }

    /// 当前段里有没有光标或选区：有时按键交给它（移动光标、编辑），否则按键滚动整个标签。
    pub(in crate::app) fn combined_caret(&self) -> bool {
        let Some(tab) = self.combined_tab() else {
            return false;
        };
        let section = tab.current.and_then(|i| tab.sections.get(i));
        matches!(section, Some(Section { body: Body::Ready(view), .. })
            if view.editing || view.read_selection.is_some())
    }

    /// 次要操作在窄栏用菜单显示，顺序、命令与宽栏相同。
    pub(crate) fn combined_tools(&self) -> Vec<(CombinedHit, &'static str)> {
        use CombinedHit::*;
        let mut tools = vec![];
        if self.combined_tab().is_some_and(|t| !t.sections.is_empty()) {
            let label = if self.combined_files_folded() {
                t!("git-combined-expand-files")
            } else {
                t!("git-combined-collapse-files")
            };
            tools.push((FoldFiles, label));
        }
        tools.push((Previous, t!("git-combined-previous")));
        tools.push((Next, t!("git-combined-next")));
        tools.push((
            Collapse,
            if self.combined_collapses() {
                t!("workspace-tip-expand-unchanged")
            } else {
                t!("workspace-tip-collapse-unchanged")
            },
        ));
        tools.push((
            Layout,
            if self.editor.diff_unified {
                t!("workspace-tip-diff-side-by-side")
            } else {
                t!("workspace-tip-diff-inline")
            },
        ));
        if self.combined_commit().is_none() {
            tools.push((View, t!("settings-git-combined-diff")));
        }
        // 窄栏的段头可能容不下批注按钮；选区操作也可从工具栏或更多菜单进入。
        if let Some(tab) = self.combined_tab()
            && let Some(i) = tab.current
            && let Some(Section {
                body: Body::Ready(view),
                ..
            }) = tab.sections.get(i)
            && view.read_selection.is_some()
        {
            tools.push((Note(i), t!("git-note-add")));
        }
        tools
    }

    /// 点了标签上的 `hit`。
    pub(in crate::app) fn press_combined(&mut self, hit: CombinedHit) {
        match hit {
            CombinedHit::Header(i) => {
                if let Some(tab) = self.git.combined.as_mut() {
                    tab.select_section(i);
                }
                self.focus = Focus::Editor;
                if self.pointer.modifiers.alt_key() {
                    // 按住 ⌥ 点段头：全部折叠或全部展开，跟着这一段要变成的样子。
                    self.finish_combined_fold(true);
                    let sections = self.combined_tab().map_or(&[][..], |t| &t.sections[..]);
                    let folded = sections.get(i).is_some_and(|s| s.folded);
                    self.fold_all_combined(!folded);
                } else {
                    self.toggle_combined_section(i);
                }
            }
            CombinedHit::OpenFile(i) => self.open_combined_file(i),
            CombinedHit::OpenDiff(i) => self.open_combined_diff(i),
            CombinedHit::ToggleVisual(i) => self.toggle_combined_svg_visual(i),
            CombinedHit::Scope => self.cycle_combined_scope(),
            CombinedHit::More => {
                let tools = self.combined_tools();
                let titles = tools.iter().map(|(_, title)| (*title).to_owned()).collect();
                let identity = |tab: &CombinedTab| (tab.review_id, tab.generation);
                let review = self.combined_tab().map(identity);
                self.choose_titles(titles, move |app, i| {
                    if app.combined_active() && app.combined_tab().map(identity) == review {
                        app.press_combined(tools[i].0);
                    }
                });
            }
            CombinedHit::Note(i) => self.open_review_note(i),
            CombinedHit::Notes => self.review_notes(),
            CombinedHit::MergeReviewed => self.confirm_reviewed_merge(),
            CombinedHit::Review(i) => self.toggle_reviewed(i),
            CombinedHit::NextUnread => self.next_unread(),
            CombinedHit::Previous => self.step_combined_change(false),
            CombinedHit::Next => self.step_combined_change(true),
            CombinedHit::FoldFiles => self.fold_all_combined(!self.combined_files_folded()),
            CombinedHit::Collapse => self.settings_toggle(crate::layout::Setting::DiffCollapse),
            CombinedHit::Layout => self.settings_toggle(crate::layout::Setting::DiffInline),
            CombinedHit::View => self.toggle_combined_diff(),
        }
        self.request_redraw();
    }
}
