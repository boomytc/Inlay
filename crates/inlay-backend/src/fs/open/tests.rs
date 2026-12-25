//! 打开：开头的一段、可重复的顺序读取、按偏移读取，以及文件被替换后句柄的指向。

use std::io::Read;
use std::path::PathBuf;

use super::*;
use crate::{Target, virtual_path};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("inlay-backend-open-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_head_and_the_whole_content_come_from_one_opening() {
    let dir = scratch("read");
    let file = dir.join("note.txt");
    std::fs::write(&file, "0123456789").unwrap();

    let mut opened = open(&file, 4).unwrap();
    assert_eq!(opened.head, b"0123");
    assert_eq!((opened.metadata.len, opened.metadata.is_file()), (10, true));
    // 顺序读取每次都从开头开始，与已读出的开头无关。
    for _ in 0..2 {
        let mut all = Vec::new();
        opened.reader().unwrap().read_to_end(&mut all).unwrap();
        assert_eq!(all, b"0123456789");
    }
    // 文件比要求的开头短时，开头就是全部内容。
    assert_eq!(open(&file, 64).unwrap().head, b"0123456789");
    assert!(open(&file, 0).unwrap().head.is_empty());
    assert_eq!(
        open(dir.join("missing"), 4).err().unwrap().kind(),
        io::ErrorKind::NotFound
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn handles_read_at_offsets_and_keep_the_file_they_opened() {
    let dir = scratch("handle");
    let file = dir.join("data.bin");
    std::fs::write(&file, "abcdefgh").unwrap();
    let handle = Handle::open(&file).unwrap();
    let copy = handle.try_clone().unwrap();
    let expected: [u8; 32] = Sha256::digest(b"abcdefgh").into();
    assert_eq!(digest(&file, None).unwrap(), expected);
    assert_eq!(
        handle.digest(Some(0)).unwrap(),
        <[u8; 32]>::from(Sha256::digest(b""))
    );
    assert_eq!(
        handle.digest(Some(3)).unwrap(),
        <[u8; 32]>::from(Sha256::digest(b"abc"))
    );

    let mut buf = [0u8; 3];
    assert_eq!(handle.read_at(2, &mut buf).unwrap(), 3);
    assert_eq!(&buf, b"cde");
    assert_eq!(copy.read_at(6, &mut buf).unwrap(), 2);
    assert_eq!(&buf[..2], b"gh");
    assert_eq!(handle.read_at(8, &mut buf).unwrap(), 0);
    // 读满缓冲区，或在文件末尾提前结束。
    let mut wide = [0u8; 6];
    assert_eq!(handle.read_full(1, &mut wide).unwrap(), 6);
    assert_eq!(&wide, b"bcdefg");
    assert_eq!(handle.read_full(5, &mut wide).unwrap(), 3);
    assert_eq!(&wide[..3], b"fgh");
    assert_eq!(handle.read_full(20, &mut wide).unwrap(), 0);
    assert_eq!(handle.metadata().unwrap().len, 8);

    // 文件被改名替换：句柄仍指向打开时的内容，路径上已是新文件。
    let fresh = dir.join("fresh");
    std::fs::write(&fresh, "REPLACED-CONTENT").unwrap();
    crate::local::replace_file(&fresh, &file).unwrap();
    assert_eq!(handle.read_at(0, &mut buf).unwrap(), 3);
    assert_eq!(&buf, b"abc");
    assert_eq!(handle.metadata().unwrap().len, 8);
    assert_eq!(crate::fs::metadata(&file).unwrap().len, 16);
    assert_eq!(handle.digest(None).unwrap(), expected);
    assert_ne!(digest(&file, None).unwrap(), expected);
    drop((handle, copy));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn virtual_paths_need_a_connection() {
    let file = virtual_path(&Target::new("unconnected-open").unwrap(), b"/etc/hosts");
    assert_eq!(
        open(&file, 16).err().unwrap().kind(),
        io::ErrorKind::NotConnected
    );
}

#[test]
fn in_place_edits_with_restored_mtime_change_metadata() {
    let dir = scratch("change-time");
    let path = dir.join("file");
    std::fs::write(&path, "old").unwrap();
    let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
    let opened = open(&path, 0).unwrap();
    let before = opened.metadata;
    let handle = opened.into_handle();
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, "new").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    let after = crate::fs::metadata(&path).unwrap();
    assert_eq!(before.identity(), after.identity());
    assert_eq!((before.len, before.modified), (after.len, after.modified));
    assert_ne!(before, after);
    assert_eq!(handle.metadata().unwrap(), after);
    drop(handle);
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn equal_timestamps_cannot_hide_a_replacement_from_any_lookup() {
    use std::os::windows::fs::FileTimesExt;
    let dir = scratch("equal-times");
    let path = dir.join("file");
    let temp = dir.join("next");
    let stamp = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for (target, bytes) in [(&path, b"old"), (&temp, b"new")] {
        std::fs::write(target, bytes).unwrap();
        let file = std::fs::File::options().write(true).open(target).unwrap();
        file.set_times(
            std::fs::FileTimes::new()
                .set_created(stamp)
                .set_modified(stamp),
        )
        .unwrap();
    }
    let opened = open(&path, 0).unwrap();
    let old = opened.metadata;
    let handle = opened.into_handle();
    assert!(old.identity().is_some());
    assert_eq!(old, crate::fs::metadata(&path).unwrap());
    crate::local::replace_file(&temp, &path).unwrap();
    let new = crate::fs::metadata(&path).unwrap();
    assert_eq!((old.len, old.modified), (new.len, new.modified));
    assert_eq!(old.identity(), handle.metadata().unwrap().identity());
    assert_ne!(old.identity(), new.identity());
    assert_eq!(new, open(&path, 0).unwrap().metadata);
    assert_eq!(
        new,
        crate::fs::metadata_many(&[&path])[0]
            .as_ref()
            .copied()
            .unwrap()
    );
    drop(handle);
    std::fs::remove_dir_all(dir).unwrap();
}
