use super::*;
use crate::test_util::scratch;
use std::fs;

#[test]
fn a_large_utf8_rope_still_follows_real_appends() {
    let dir = scratch("append-utf8-rope");
    let path = dir.join("app.log");
    let body = "中文\r\n".repeat(160_000);
    fs::write(&path, format!("\u{feff}{body}")).unwrap();
    let mut doc = Document::open(DocumentId(1), path.clone()).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all("追加\r\n".as_bytes())
        .unwrap();
    assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Appended);
    assert_eq!(doc.text().line_content(160_000).slice(), "追加");
    assert_eq!(doc.encoding, Encoding::Utf8Bom);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_rewritten_prefix_invalidates_the_large_file_index() {
    let dir = scratch("append-large-rewrite");
    let path = dir.join("app.log");
    let pad = "abcdefgh\n".repeat(140_000);
    fs::write(&path, format!("{pad}OLD\n{pad}")).unwrap();
    let mut large = LargeText::open(fs::File::open(&path).unwrap()).unwrap();
    // 等长改动引入新换行。继续沿用旧检查点会使后面的行号全部错位。
    fs::write(&path, format!("{pad}N\nW\n{pad}tail\n")).unwrap();
    assert_eq!(large.grow(), None);
    assert!(large.original_changed());
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_remote_rewrite_with_growth_replaces_the_local_mirror_before_saving() {
    use std::os::unix::ffi::OsStrExt;

    let dir = scratch("append-remote-rewrite");
    let local = dir.join("app.log");
    let line = format!("{}\n", "a".repeat(255));
    let pad = line.repeat(LARGE_FILE as usize / 2 / line.len());
    fs::write(&local, format!("{pad}OLD\n{pad}")).unwrap();
    let target = crate::test_util::loopback("append-remote-rewrite");
    let path = inlay_backend::virtual_path(&target, local.as_os_str().as_bytes());
    let mut doc = Document::open(DocumentId(1), path).unwrap();
    assert!(doc.is_large() && !doc.readonly);
    let new = format!("{pad}NEW\n{pad}tail\n");
    fs::write(&local, &new).unwrap();
    assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Reloaded);
    doc.execute(Command::Insert("mine\n".into()), 10, 4);
    doc.save().unwrap();
    assert!(fs::read_to_string(&local).unwrap() == format!("mine\n{new}"));
    inlay_backend::remote::disconnect(&target);
    fs::remove_dir_all(dir).unwrap();
}
