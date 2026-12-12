//! 待提交差异的范围和篇幅。

use super::*;

#[test]
fn pending_patch_follows_the_commit() {
    let Some(git) = real_git() else {
        return;
    };
    let dir = crate::test_util::scratch("git-commit-patch");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    let cancel = Cancel::default();
    let limits = PatchLimits {
        keep: 1 << 10,
        max_files: 10,
    };
    init_repo(&root);
    let (a, b) = (root.join("a.rs"), root.join("b.rs"));
    std::fs::write(&a, "one\n").unwrap();
    git.stage(&root, std::slice::from_ref(&a)).unwrap();
    let picked = git.pending_patch(&root, false, std::slice::from_ref(&a), limits, &cancel);
    assert!(picked.unwrap().files[0].text.contains("+one"));
    std::fs::write(&a, "unsaved in index\n").unwrap();
    let work = git
        .pending_patch(&root, false, std::slice::from_ref(&a), limits, &cancel)
        .unwrap();
    let staged = git
        .pending_patch(&root, true, std::slice::from_ref(&a), limits, &cancel)
        .unwrap();
    assert!(work.files[0].text.contains("+unsaved in index"));
    assert!(staged.files[0].text.contains("+one"));
    git.commit(&root, "first", false, false).unwrap();

    std::fs::write(&a, "one\ntwo\n").unwrap();
    std::fs::write(&b, "b\n").unwrap();
    git.stage(&root, std::slice::from_ref(&b)).unwrap();
    git.commit(&root, "second", false, false).unwrap();
    let picked = git.pending_patch(&root, false, std::slice::from_ref(&a), limits, &cancel);
    let picked = picked.unwrap();
    assert_eq!(picked.files.len(), 1);
    assert!(
        picked.files[0]
            .text
            .starts_with("diff --git a/a.rs b/a.rs\n")
    );
    assert!(picked.files[0].text.ends_with("+two\n"));
    assert!(!picked.files[0].truncated);
    let staged = git
        .pending_patch(&root, true, &[], limits, &cancel)
        .unwrap();
    assert_eq!(staged, PendingPatch::default());
    let _ = remove_repo(&dir);
}

/// 补丁读取时即按上限截断：每个文件只保留开头的整行，标记省略；读满文件数后停止。
#[test]
fn pending_patch_keeps_only_the_start_of_each_file() {
    let Some(git) = real_git() else {
        return;
    };
    let dir = crate::test_util::scratch("git-commit-patch-limits");
    let root = inlay_config::files::canonicalize(&dir).unwrap();
    let cancel = Cancel::default();
    init_repo(&root);
    let files: Vec<PathBuf> = (0..3).map(|i| root.join(format!("{i}.txt"))).collect();
    for file in &files {
        std::fs::write(file, "start\n").unwrap();
    }
    git.stage(&root, &files).unwrap();
    git.commit(&root, "first", false, false).unwrap();
    let body: String = (0..2000).map(|i| format!("line {i}\n")).collect();
    for file in &files {
        std::fs::write(file, &body).unwrap();
    }

    let limits = PatchLimits {
        keep: 1 << 10,
        max_files: 2,
    };
    let patch = git
        .pending_patch(&root, false, &files, limits, &cancel)
        .unwrap();
    assert!(patch.partial);
    assert_eq!(patch.files.len(), 2);
    for file in &patch.files {
        assert!(file.text.len() <= 1 << 10 && file.text.ends_with('\n'));
        assert!(file.truncated);
    }
    let _ = remove_repo(&dir);
}
