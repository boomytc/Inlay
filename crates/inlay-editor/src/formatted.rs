//! 在编辑器事务内采用格式化结果。
use crate::{Content, Document};
use inlay_core::{Change, EditKind, Selection, Transaction, diff, indent};
use inlay_i18n::t;
use ropey::Rope;

impl Document {
    /// 返回要交给格式化工具的内容。
    ///
    /// # Errors
    ///
    /// 文档只读（含预览、二进制、无法解码）或属于大文件时返回原因。
    pub fn format_source(&self) -> Result<Rope, String> {
        if let Some(reason) = self.readonly_reason() {
            return Err(reason.to_owned());
        }
        match &self.text {
            Content::Rope(rope) => Ok(rope.clone()),
            Content::Large(_) => Err(t!("format-file-too-large").to_owned()),
        }
    }

    /// 用格式化的结果替换内容：算一次修改，⌘Z 一次还原；选区跟随原来的文字移动，并重新检测缩进。
    ///
    /// `top` 是窗口第一行的行首位置（字符偏移），与选区一起换算，返回换算后的位置。
    ///
    /// 内容与送去格式化时不一样（期间又被修改，或从磁盘重新加载过）时不做任何改动，返回 `None`。
    /// 不能用撤销记录的版本号判断：重新加载会清空撤销记录，版本号可能回到原来的值。
    pub fn apply_formatted(
        &mut self,
        sent: &Rope,
        changes: Vec<Change>,
        top: usize,
    ) -> Option<usize> {
        if self.text.rope() != Some(sent) || self.readonly_reason().is_some() {
            return None;
        }
        if changes.is_empty() {
            return Some(top);
        }

        let before = self.selection;
        // `map_positions` 按输入的数量返回位置，因此这里正好取到三个。
        let mapped = diff::map_positions(&changes, &[before.anchor, before.head, top]);
        let after = Selection::new(mapped[0], mapped[1]);
        self.apply(Transaction::new(changes, before, after, EditKind::Other));
        self.goal_cell = None;
        self.detected_indent = indent::detect(&self.text);
        Some(mapped[2])
    }
}

#[test]
fn results_apply_as_one_undo_step_and_follow_the_text() {
    use crate::{Command, DocumentId};

    let old = "fn a() {\n  call(x)\n}\n";
    let new = "fn a() {\n    call(x);\n}\n";
    let mut doc = Document::from_text(DocumentId(1), old);
    doc.set_language("a.rs");
    doc.detected_indent = inlay_core::indent::detect(doc.text());
    doc.selection = Selection::new(old.find("call").unwrap(), old.find("(x)").unwrap());
    let sent = doc.format_source().unwrap();

    let top = doc.apply_formatted(&sent, diff::line_changes(old, new), old.find('}').unwrap());
    assert_eq!(top, new.find('}'), "窗口第一行跟着一起换算");
    assert_eq!(doc.text_range(0, usize::MAX).unwrap(), new);
    assert_eq!(
        doc.selection,
        Selection::new(new.find("call").unwrap(), new.find("(x)").unwrap())
    );
    assert_eq!(
        doc.indent(),
        inlay_core::Indent::Spaces(4),
        "缩进跟着重新识别"
    );

    doc.execute(Command::Undo, 10, 4);
    assert_eq!(doc.text_range(0, usize::MAX).unwrap(), old, "⌘Z 一次就还原");
    assert!(!doc.is_dirty());

    // 送去格式化之后文档又被修改：不改动。
    let sent = doc.format_source().unwrap();
    doc.execute(Command::Insert("y".into()), 10, 4);
    let typed = doc.text_range(0, usize::MAX).unwrap();
    assert_eq!(
        doc.apply_formatted(&sent, diff::line_changes(old, new), 0),
        None
    );
    assert_eq!(doc.text_range(0, usize::MAX).unwrap(), typed);

    // 只读文档不提供格式化的内容。
    doc.readonly = true;
    assert!(doc.format_source().is_err());
}
