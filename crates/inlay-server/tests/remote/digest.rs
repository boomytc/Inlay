use super::*;

#[test]
fn remote_digest_returns_only_the_digest_and_guards_the_final_write() {
    let target = connect("digest");
    let dir = scratch("digest");
    let local = dir.join("file");
    let file = through(&target, &local);
    let len = 3_000_000;
    std::fs::write(&local, vec![b'x'; len]).unwrap();
    let before = remote::received_bytes(&target);
    let handle = fs::Handle::open(&file).unwrap();
    assert_eq!(remote::received_bytes(&target), before);
    let original = fs::digest(&file, None).unwrap();
    assert_eq!(original, fs::digest(&local, None).unwrap());
    assert_eq!(
        handle.digest(Some(len as u64 - 1)).unwrap(),
        fs::digest(&local, Some(len as u64 - 1)).unwrap()
    );
    assert_eq!(remote::received_bytes(&target) - before, 2 * (9 + 32));
    assert_eq!(
        handle.digest(Some(len as u64 + 1)).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );

    // 在上传期间改写，仅修改最后一个字节，保留修改时间和文件身份。
    let meta = fs::metadata(&file).unwrap();
    let stamp = std::fs::metadata(&local).unwrap().modified().unwrap();
    let options = fs::SaveOptions {
        expected: Some(original),
        in_memory: true,
        ..Default::default()
    };
    let result = fs::save(&file, &options, |out| {
        use std::os::unix::fs::FileExt;
        out.write_all(b"mine")?;
        let changed = std::fs::File::options().write(true).open(&local)?;
        changed.write_all_at(b"y", len as u64 - 1)?;
        changed.set_modified(stamp)
    });
    assert!(matches!(result, Err(fs::SaveError::Changed)), "{result:?}");
    let now = fs::metadata(&file).unwrap();
    assert_eq!(
        (now.identity(), now.modified, now.len),
        (meta.identity(), meta.modified, meta.len)
    );
    assert_eq!(now, fs::metadata(&local).unwrap());
    let current = fs::digest(&file, None).unwrap();
    assert_ne!(original, current);
    let options = fs::SaveOptions {
        expected: Some(current),
        ..options
    };
    let saved = fs::save(&file, &options, |out| out.write_all(b"mine")).unwrap();
    assert_eq!(saved, fs::metadata(&local).unwrap());
    assert_eq!(std::fs::read(&local).unwrap(), b"mine");
    remote::disconnect(&target);
    std::fs::remove_dir_all(dir).unwrap();
}
