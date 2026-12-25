use super::*;
use crate::test_util::scratch;
use std::fs;
use std::io::{Seek, SeekFrom};

fn rewrite(path: &Path, offset: u64, data: &[u8]) {
    let before = inlay_backend::fs::metadata(path).unwrap();
    let mut file = fs::File::options().write(true).open(path).unwrap();
    let mtime = file.metadata().unwrap().modified().unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(data).unwrap();
    file.set_modified(mtime).unwrap();
    drop(file);
    let after = inlay_backend::fs::metadata(path).unwrap();
    assert_eq!(before.identity(), after.identity());
    assert_eq!(before.len, after.len);
    assert_eq!(before.modified, after.modified);
}

#[test]
fn even_an_indistinguishable_stamp_cannot_authorize_replacing_another_body() {
    let dir = scratch("stamp-collision");
    let path = dir.join("a.txt");
    fs::write(&path, "AAA").unwrap();
    let mut doc = Document::open(DocumentId(1), path.clone()).unwrap();
    doc.execute(Command::Insert("mine ".into()), 1, 4);
    rewrite(&path, 0, b"BBB");
    // 模拟连变更时间都相同的文件系统。无事件、元数据已通过，写入方仍必须拒绝覆盖。
    doc.disk.changed = inlay_backend::fs::metadata(&path).unwrap().changed;
    assert!(doc.save().is_err());
    assert!(doc.in_conflict() && doc.is_dirty());
    assert_eq!(fs::read(&path).unwrap(), b"BBB");
    assert_eq!(doc.compare_with_disk().unwrap().unwrap().0, "BBB");
    rewrite(&path, 0, b"CCC");
    let stamp = inlay_backend::fs::metadata(&path).unwrap().changed;
    doc.disk.changed = stamp;
    doc.conflict.as_mut().unwrap().changed = stamp;
    assert!(!doc.keep_mine());
    assert!(doc.in_conflict());
    assert_eq!(fs::read(&path).unwrap(), b"CCC");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn raw_digest_tracks_bom_and_legacy_bytes_across_repeated_saves() {
    let dir = scratch("raw-digest");
    for (name, bytes) in [
        ("bom.txt", b"\xef\xbb\xbfabc\r\n".as_slice()),
        ("utf16.txt", b"\xff\xfeA\0B\0\r\0\n\0"),
        ("escape.properties", br"key=\u4f60\u597d"),
    ] {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        let mut doc = Document::open(DocumentId(1), path.clone()).unwrap();
        for _ in 0..2 {
            assert_eq!(
                doc.disk.digest,
                Some(inlay_backend::fs::digest(&path, None).unwrap())
            );
            doc.execute(Command::Insert("x".into()), 1, 4);
            doc.save().unwrap();
        }
        assert_eq!(
            doc.disk.digest,
            Some(inlay_backend::fs::digest(&path, None).unwrap())
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn attribute_changes_do_not_discard_edits_or_undo() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("only-mode");
    let path = dir.join("a.txt");
    fs::write(&path, "ABC").unwrap();
    let mut doc = Document::open(DocumentId(1), path.clone()).unwrap();
    doc.execute(Command::Insert("local".into()), 1, 4);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Unchanged);
    assert!(!doc.in_conflict());
    doc.execute(Command::Undo, 1, 4);
    assert_eq!(doc.text_range(0, 3).unwrap(), "ABC");
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn remote_content_checks_and_append_do_not_download_the_original() {
    remote_checks(crate::test_util::loopback("digest-remote"));
}

/// SSH 目标是本机，客户端和服务器访问同一临时样本。配置内的 inlay-local-check 需启动匹配的 inlay-server。
#[cfg(unix)]
#[test]
#[ignore = "需 INLAY_TEST_LOOPBACK_SSH_CONFIG 指向回环 SSH 配置"]
fn content_checks_over_loopback_ssh() {
    use inlay_backend::remote;
    let target = inlay_backend::Target::new("inlay-local-check").unwrap();
    let mut ssh = std::process::Command::new("ssh");
    ssh.args(["-T", "-o", "BatchMode=yes", "-F"])
        .arg(std::env::var_os("INLAY_TEST_LOOPBACK_SSH_CONFIG").unwrap())
        .args(["inlay-local-check", "inlay-server"]);
    remote::register(target.clone(), remote::Connection::spawn(ssh).unwrap());
    remote_checks(target);
}

#[cfg(unix)]
fn remote_checks(target: inlay_backend::Target) {
    use inlay_backend::remote;
    use std::os::unix::ffi::OsStrExt;
    use std::time::Instant;
    let dir = scratch(target.as_str());
    for mib in [3, 20] {
        let path = dir.join("events.txt");
        let block = format!("{}\n", "a".repeat(255)).repeat(4096);
        fs::write(&path, block.repeat(mib)).unwrap();
        let far = inlay_backend::virtual_path(&target, path.as_os_str().as_bytes());
        let mut doc = Document::open(DocumentId(1), far.clone()).unwrap();
        let measure = |label: &str, op: &mut dyn FnMut()| {
            let start = Instant::now();
            let before = remote::received_bytes(&target);
            let requests = remote::requests(&target);
            op();
            let bytes = remote::received_bytes(&target) - before;
            let count = remote::requests(&target) - requests;
            eprintln!(
                "{mib} MiB {label}: {bytes} reply bytes, {count} requests, {:?}",
                start.elapsed()
            );
            assert!(bytes < 8192, "{label} downloaded {bytes} bytes");
            count
        };
        let requests = measure("poll", &mut || {
            assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Unchanged)
        });
        assert_eq!(requests, 1);
        measure("event", &mut || {
            let meta = inlay_backend::fs::metadata(&far).unwrap();
            let DiskSync::Reread(job) = doc.check_disk_event_with(Some(&meta)) else {
                panic!("missing content check")
            };
            assert_eq!(doc.apply_reread(job.read()).unwrap(), DiskChange::Unchanged);
        });
        fs::File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"tail\n")
            .unwrap();
        measure("append", &mut || {
            assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Appended)
        });
        doc.execute(Command::Insert("mine\n".into()), 1, 4);
        measure("save", &mut || {
            let job = doc.begin_save().unwrap().unwrap();
            doc.finish_save(job.run()).unwrap();
        });
        fs::File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"tail\n")
            .unwrap();
        measure("append after save", &mut || {
            assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Appended)
        });
        let saved = fs::read(&path).unwrap();
        assert!(saved.starts_with(b"mine\n") && saved.ends_with(b"tail\ntail\n"));
        doc.execute(Command::Insert("again\n".into()), 1, 4);
        let mut job = doc.begin_save().unwrap();
        let middle = (mib as u64) << 19;
        rewrite(&path, middle, b"ZX");
        measure("reject", &mut || {
            assert!(doc.finish_save(job.take().unwrap().run()).is_err())
        });
        assert!(doc.is_dirty() && doc.in_conflict());
        let mut expected = saved;
        expected[middle as usize..][..2].copy_from_slice(b"ZX");
        assert!(fs::read(&path).unwrap() == expected);
        // 远端文档的编辑原文是本机副本，还能保留，但只能确认当前这一版。
        let version = doc.disk_stamp();
        let confirm = doc.prepare_keep_mine(version);
        assert!(confirm().is_some());
        rewrite(&path, middle, b"YX");
        measure("reject stale approval", &mut || {
            assert!(!doc.keep_mine_if(version))
        });
        assert!(doc.is_dirty() && doc.in_conflict());
    }
    remote::disconnect(&target);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn an_alias_does_not_turn_an_overwrite_into_a_new_file() {
    let dir = scratch("rewrite-alias");
    let path = dir.join("source.txt");
    let link = dir.join("link.txt");
    let hard = dir.join("hard.txt");
    fs::write(&path, "old").unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    fs::hard_link(&path, &hard).unwrap();
    let mut doc = Document::open(DocumentId(1), path.clone()).unwrap();
    doc.execute(Command::Insert("mine ".into()), 1, 4);
    rewrite(&path, 0, b"new");
    for alias in [&link, &hard] {
        assert!(doc.write_copy(alias).is_err());
        assert!(doc.save_as(alias.clone()).is_err());
        assert_eq!(doc.path.as_ref(), Some(&path));
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
    let copy = dir.join("copy.txt");
    doc.save_as(copy.clone()).unwrap();
    assert_eq!(fs::read(&copy).unwrap(), b"mine old");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn in_place_rewrites_invalidate_on_demand_views() {
    let dir = scratch("rewrite-views");
    for name in ["a.png", "a.mp4", "a.bin"] {
        let path = dir.join(name);
        fs::write(&path, "old").unwrap();
        let opened = if name == "a.bin" {
            Document::read_hex(&path)
        } else {
            Document::read_any(&path)
        };
        let mut doc = Document::from_opened(DocumentId(1), path.clone(), opened);
        if let Some(view) = &doc.hex {
            assert_eq!(view.bytes(0, 3), b"old");
        }
        let before = inlay_backend::fs::metadata(&path).unwrap();
        assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Unchanged);
        rewrite(&path, 0, b"new");
        let after = inlay_backend::fs::metadata(&path).unwrap();
        if before.changed != after.changed {
            assert_eq!(doc.sync_with_disk().unwrap(), DiskChange::Reloaded);
        }
        assert!(matches!(
            doc.check_disk_event_with(Some(&after)),
            DiskSync::Done(DiskChange::Reloaded)
        ));
        if let Some(view) = &doc.hex {
            assert_eq!(view.bytes(0, 3), b"new");
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_large_file_worker_detects_rewrites_without_scanning_on_the_ui_thread() {
    let dir = scratch("large-before-save");
    let path = dir.join("events.log");
    let line = format!("{}\n", "a".repeat(255));
    fs::write(&path, line.repeat(LARGE_FILE as usize / line.len() + 1)).unwrap();
    let mut doc = Document::open(DocumentId(1), path.clone()).unwrap();
    assert!(doc.is_large());
    doc.execute(Command::Insert("local ".into()), 1, 4);
    rewrite(&path, LARGE_FILE / 2, b"ZZ");
    assert!(!doc.check_before_background_save());
    let job = doc.begin_save().unwrap().unwrap();
    assert!(doc.finish_save(job.run()).is_err());
    assert!(doc.is_dirty() && doc.in_conflict());
    // 原地改写破坏了按需读取的片段，不能谎报已保留本地原文。
    assert!(!doc.keep_mine());
    assert!(doc.in_conflict());
    assert_eq!(
        &fs::read(&path).unwrap()[LARGE_FILE as usize / 2..][..2],
        b"ZZ"
    );
    fs::remove_dir_all(dir).unwrap();
}
