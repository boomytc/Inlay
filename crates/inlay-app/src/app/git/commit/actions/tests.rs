//! 提交与回滚的测试：在指定仓库提交完成之后收下结果。

use super::*;

impl App {
    /// 测试用：在 `root` 里提交好了，收下结果。
    pub(in crate::app) fn committed_in(&mut self, root: &Path) {
        let outcome = Outcome::Committed(
            Ok(vec![Transfer {
                root: root.into(),
                head: None,
                oid: "abc1234".into(),
            }]),
            "msg".into(),
            root.into(),
        );
        let _ = self.git.commit.results.sender().send(outcome);
        self.poll_commit();
    }
}

/// 依次提交几个仓库时中途失败：说明里写明失败的仓库，前面已经提交了的一并写出。
#[test]
fn a_partly_finished_commit_names_what_was_committed() {
    assert_eq!(commit_failure(&[], Path::new("/w/a"), "hook"), "a: hook");
    let done = ["/w/a", "/w/b"].map(|root| Transfer {
        root: root.into(),
        head: None,
        oid: "abc1234".into(),
    });
    let text = commit_failure(&done, Path::new("/w/c"), "hook");
    assert!(
        text.contains("a") && text.contains("b") && text.contains("c"),
        "{text}"
    );
    assert!(text.ends_with("hook"), "{text}");
}
