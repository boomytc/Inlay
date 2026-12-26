//! 复用批量审阅的列表与差异，特殊操作由各自的版本凭据验证，不能落入搜索替换的写入路径。
use super::checkpoints::Comparison;
use super::three_way::Merge;
use super::*;

pub(super) enum Plan {
    Snapshot(Box<Comparison>),
    Merge(Box<Merge>),
}

impl Plan {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Snapshot(_) => t!("cmd-workspace-checkpoints"),
            Self::Merge(_) => t!("disk-merge-title"),
        }
    }

    pub(super) fn sides(&self, index: usize) -> (String, String, Rope) {
        match self {
            Self::Snapshot(p) => p.sides(index),
            Self::Merge(m) => m.sides(index),
        }
    }

    pub(super) fn hunk(&self, index: usize) -> Option<usize> {
        match self {
            Self::Snapshot(p) => p.hunk(index),
            Self::Merge(_) => None,
        }
    }
}

impl Row {
    pub(super) fn preview(name: String, before: Rope) -> Self {
        Self {
            id: DocumentId(0),
            name,
            before,
            checked: false,
        }
    }
}

impl Review {
    pub(crate) fn checkable(&self) -> bool {
        match &self.plan {
            None => true,
            Some(Plan::Merge(_)) => false,
            Some(Plan::Snapshot(p)) => p.restoring(),
        }
    }
    pub(crate) fn apply_enabled(&self) -> bool {
        if self.pending.is_some() && self.plan.is_some() {
            return false;
        }
        match &self.plan {
            Some(Plan::Merge(m)) => self.selected > 0 || m.resolved(),
            Some(Plan::Snapshot(p)) if !p.restoring() => false,
            _ => self.rows.iter().any(|r| r.checked),
        }
    }
    pub(crate) fn apply_label(&self) -> String {
        match &self.plan {
            Some(Plan::Snapshot(p)) if !p.restoring() => t!("checkpoint-readonly").into(),
            Some(Plan::Snapshot(p)) => t!("checkpoint-restore", count = p.count(&self.rows)),
            Some(Plan::Merge(_)) if self.selected > 0 => t!("disk-choose").into(),
            Some(Plan::Merge(m)) if !m.resolved() => t!("disk-pending").into(),
            Some(Plan::Merge(_)) => t!("disk-apply").into(),
            None => t!(
                "batch-apply-short",
                count = self.rows.iter().filter(|r| r.checked).count()
            ),
        }
    }
}

impl App {
    pub(super) fn preview_plan(&mut self, plan: Plan, rows: Vec<Row>) {
        if self.panels.batch.applying {
            self.flash(t!("workspace-replace-all-busy"));
            return;
        }
        if rows.is_empty() {
            self.flash(t!("checkpoint-same"));
            return;
        }
        self.panels.batch.ticket += 1;
        self.dismiss_batch();
        self.panels.batch.scroll = 0.;
        self.panels.batch.review = Some(Review {
            tab: None,
            origin: self.editor.active().map(|d| d.id),
            selected: 0,
            pending: None,
            edit: Prepared {
                open: vec![],
                loaded: vec![],
            },
            search: None,
            root: self.editor.root().map(PathBuf::from),
            plan: Some(plan),
            rows,
        });
        self.review_batch();
    }

    pub(super) fn press_plan(&mut self, action: BatchAction) {
        let Some(review) = self.panels.batch.review.as_mut() else {
            return;
        };
        match action {
            BatchAction::Cancel => self.dismiss_batch(),
            BatchAction::Select(i) => self.review_diff(i, false),
            BatchAction::Toggle(i) => {
                if let Some(Plan::Snapshot(p)) = &review.plan
                    && p.restoring()
                {
                    p.toggle(i, &mut review.rows);
                }
            }
            BatchAction::All if review.checkable() => {
                let check = review.rows.iter().any(|r| !r.checked);
                for row in &mut review.rows {
                    row.checked = check;
                }
            }
            BatchAction::Apply if review.apply_enabled() => match &review.plan {
                Some(Plan::Merge(_)) if review.selected > 0 => {
                    let index = review.selected;
                    self.pick_merge_side(index);
                }
                Some(Plan::Merge(_)) => self.apply_disk_merge(),
                Some(Plan::Snapshot(_)) => self.confirm_checkpoint_restore(),
                None => {}
            },
            _ => {}
        }
    }
}
