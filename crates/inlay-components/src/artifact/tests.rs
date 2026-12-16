//! 离线安装、镜像、损坏缓存、版本回退与清单校验。

use super::*;

fn listed(version: &'static str, content: &[u8]) -> Artifact<'static> {
    let server = Component {
        version,
        ..Component::server(3)
    };
    let text = format!("Linux-x86_64:{}:{}", content.len(), sha256(content));
    parse_manifest(server, &text).unwrap().remove(0)
}

#[test]
fn parses_the_six_release_targets_and_rejects_partial_or_ambiguous_manifests() {
    let server = Component::server(3);
    let hex = "0123456789abcdef".repeat(4);
    let text = [
        "Linux-x86_64",
        "Linux-aarch64",
        "Darwin-arm64",
        "Darwin-x86_64",
        "Windows-aarch64",
        "Windows-x86_64",
    ]
    .map(|target| format!("{target}:123:{hex}"))
    .join(" ");
    let list = parse_manifest(server, &text).unwrap();
    assert_eq!(list.len(), 6);
    assert_eq!(list[2].system(), "Darwin-arm64");
    assert_eq!(list[2].digest(), "0123456789abcdef");
    assert!(parse_manifest(server, "").is_none());
    assert!(parse_manifest(Component::terminal(11), &text).is_none());
    for wrong in [
        "x",
        ":1:",
        "x-y:big:",
        "Linux-x86_64:1:ABC",
        &format!("Windows-x86_64:123:{hex}"),
        &format!("z-x:0:{hex}"),
        &format!("../../s-x:1:{hex}"),
        &format!("z-x:1:{hex}:x"),
    ] {
        assert!(parse_manifest(server, &format!("{text} {wrong}")).is_none());
    }
    for bad in [
        "",
        "0a1b2c3d4e5f6071",
        "Linux-x86_64.d",
        "Linux-",
        "-x86_64",
        "a-b-c",
    ] {
        assert!(!is_system(bad));
    }
}

#[test]
fn download_channels_are_deduplicated_in_order() {
    let entry = listed("1.2.3", b"program");
    assert_eq!(
        entry.urls(
            "main=https://primary/beta/ mirror=https://mirror/beta dup=https://primary/beta invalid"
        ),
        vec![
            "https://primary/beta/inlay-server-1.2.3-Linux-x86_64",
            "https://mirror/beta/inlay-server-1.2.3-Linux-x86_64"
        ]
    );
}

fn offline(_: &str, _: u64) -> Result<Vec<u8>, ()> {
    panic!("unexpected download")
}

#[test]
fn uses_offline_or_cached_program_only_after_verification() {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::new(Some(root.path().into()));
    let dirs = [root.path().join("offline")];
    fs::create_dir(&dirs[0]).unwrap();
    let item = listed("1", b"server");
    let urls = ["bad".to_owned(), "good".to_owned()];
    let installed = dirs[0].join(item.installed_name());
    fs::write(&installed, b"server").unwrap();
    assert_eq!(
        cache.acquire(&item, &dirs, &urls, offline).unwrap(),
        b"server"
    );
    fs::write(&installed, b"sErver").unwrap();
    let bytes = cache
        .acquire(&item, &dirs, &urls, |url, size| {
            assert_eq!(size, 6);
            Ok::<_, ()>(if url == "good" { b"server" } else { b"broken" }.to_vec())
        })
        .unwrap();
    assert_eq!(bytes, b"server");
    assert_eq!(
        cache.acquire(&item, &dirs, &urls, offline).unwrap(),
        b"server"
    );
    fs::write(cache.path(&item).unwrap(), b"broken").unwrap();
    assert_eq!(
        cache.acquire(&item, &dirs, &[], offline),
        Err(FetchError::Unavailable)
    );
    assert_eq!(
        cache.acquire(&item, &dirs, &urls, |_, _| Ok::<_, ()>(b"broken".to_vec())),
        Err(FetchError::Invalid)
    );
    let legacy = root.path().join("servers").join(item.digest());
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join(item.installed_name()), b"server").unwrap();
    assert_eq!(
        cache.acquire(&item, &dirs, &urls, offline).unwrap(),
        b"server"
    );
}

#[test]
fn failed_upgrade_keeps_previous_verified_cache() {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::new(Some(root.path().into()));
    let one = listed("1", b"old");
    let two = listed("2", b"new");
    let urls = ["download".to_string()];
    cache
        .acquire(&one, &[], &urls, |_, _| Ok::<_, ()>(b"old".to_vec()))
        .unwrap();
    let dir = cache.path(&one).unwrap().parent().unwrap().to_owned();
    fs::write(dir.join("notes"), "keep").unwrap();
    assert_eq!(
        cache.acquire(&two, &[], &urls, |_, _| Err("offline")),
        Err(FetchError::Download("offline"))
    );
    assert!(!cache.path(&two).unwrap().exists());
    assert_eq!(cache.acquire(&one, &[], &urls, offline).unwrap(), b"old");
    cache
        .acquire(&two, &[], &urls, |_, _| Ok::<_, ()>(b"new".to_vec()))
        .unwrap();
    assert_eq!(cache.acquire(&two, &[], &urls, offline).unwrap(), b"new");
    assert_eq!(cache.acquire(&one, &[], &urls, offline).unwrap(), b"old");
    assert!(dir.join("notes").is_file());
}

#[test]
fn corrupt_intervening_version_does_not_displace_the_last_working_one() {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::new(Some(root.path().into()));
    let urls = ["download".to_string()];
    let old = listed("1", b"old");
    let newer = listed("2", b"new");
    let latest = listed("3", b"latest");
    cache
        .acquire(&old, &[], &urls, |_, _| Ok::<_, ()>(b"old".to_vec()))
        .unwrap();
    cache
        .acquire(&newer, &[], &urls, |_, _| Ok::<_, ()>(b"new".to_vec()))
        .unwrap();
    fs::write(cache.path(&newer).unwrap(), b"bad").unwrap();
    cache
        .acquire(&latest, &[], &urls, |_, _| Ok::<_, ()>(b"latest".to_vec()))
        .unwrap();
    assert_eq!(cache.acquire(&old, &[], &urls, offline).unwrap(), b"old");
    assert_eq!(
        cache.acquire(&latest, &[], &urls, offline).unwrap(),
        b"latest"
    );
    assert!(!cache.path(&newer).unwrap().exists());
}

#[test]
#[cfg(unix)]
fn a_redirected_cache_is_skipped() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(other.path(), root.path().join("components")).unwrap();
    let cache = Cache::new(Some(root.path().into()));
    let item = listed("1", b"server");
    let urls = ["download".to_string()];
    let verified = cache
        .acquire(&item, &[], &urls, |_, _| Ok::<_, ()>(b"server".to_vec()))
        .unwrap();
    assert_eq!(verified, b"server");
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
}
