//! 仅测试构建提供的双角色进程。父进程运行真实管道测试，子进程模拟组件和协议故障。
//! 关闭测试框架，让 stdout 只携带协议帧。

use std::io::{self, Write};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use inlay_components::{
    Process,
    protocol::{Error, MAX_PAYLOAD, MAX_REPLY, Message, Offer, Session},
};

const WAIT: Duration = Duration::from_secs(15);
const SHORT: Duration = Duration::from_millis(150);

fn worker(mode: &str) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    if mode == "no-hello" {
        std::thread::sleep(WAIT);
        return Ok(());
    }
    let caps = if mode == "no-capabilities" { 0 } else { 0b111 };
    let min = if mode == "outdated" { 6 } else { 2 };
    Message::Hello(Offer::new(min, 7, caps).unwrap()).write(&mut output)?;
    assert_eq!(
        Message::read(&mut input)?,
        Message::Ready(Offer::new(5, 5, 1).unwrap())
    );
    if mode == "blocked" {
        std::thread::sleep(WAIT);
        return Ok(());
    }
    while let Message::Request(id, bytes) = Message::read(&mut input)? {
        match mode {
            "bad-id" => Message::Done(id + 1, bytes).write(&mut output)?,
            "oversized" => {
                output.write_all(&u32::MAX.to_le_bytes())?;
                output.flush()?;
            }
            "excess" => {
                for _ in 0..=MAX_REPLY / MAX_PAYLOAD {
                    Message::Chunk(id, vec![1; MAX_PAYLOAD]).write(&mut output)?;
                }
            }
            "cancel" => {
                assert_eq!(Message::read(&mut input)?, Message::Cancel(id));
                let marker = std::env::var_os("INLAY_TEST_CANCELLATION").unwrap();
                std::fs::write(marker, "received")?;
                Message::Error(id, b"cancelled".to_vec()).write(&mut output)?;
            }
            "disconnect" => return Ok(()),
            "normal" if bytes == b"request-cancel" => {
                assert_eq!(Message::read(&mut input)?, Message::Cancel(id));
                Message::Error(id, b"cancelled".to_vec()).write(&mut output)?;
            }
            #[cfg(unix)]
            "normal" if bytes == b"staged-path" => {
                use std::os::unix::ffi::OsStrExt;
                let path = std::env::current_exe()?;
                Message::Done(id, path.as_os_str().as_bytes().to_vec()).write(&mut output)?;
            }
            "normal" if bytes.is_empty() => {
                Message::Error(id, b"missing".to_vec()).write(&mut output)?
            }
            "normal" => {
                Message::Chunk(id, id.to_le_bytes().to_vec()).write(&mut output)?;
                Message::Done(id, bytes).write(&mut output)?;
            }
            _ => panic!("unexpected request"),
        }
    }
    Ok(())
}

fn open(mode: &str, marker: Option<&std::path::Path>) -> Result<Session, Error> {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--inlay-fixture", mode]);
    if let Some(marker) = marker {
        command.env("INLAY_TEST_CANCELLATION", marker);
    }
    let process = Process::spawn(&mut command)?;
    Session::connect(
        process,
        Offer::new(1, 5, 1).unwrap(),
        if mode == "no-hello" { SHORT } else { WAIT },
    )
}

fn main() {
    let here = std::env::current_exe().unwrap();
    if let Some(version) = here
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .trim_end_matches(".exe")
        .strip_prefix("inlay-fixture-")
    {
        let mode = match version {
            "1.0.0" => "normal",
            "2.0.0" => "outdated",
            "3.0.0" => "disconnect",
            "4.0.0" => "no-hello",
            _ => panic!("unexpected release"),
        };
        let _ = worker(mode);
        return;
    }

    if std::env::args().nth(1).as_deref() == Some("--inlay-fixture") {
        let _ = worker(&std::env::args().nth(2).unwrap());
        return;
    }
    let cancel = AtomicBool::new(false);
    let mut service = open("normal", None).unwrap();
    assert_eq!(service.version(), 5);
    assert!(
        matches!(service.call(Vec::new(), WAIT, &cancel), Err(Error::Rejected(reason)) if reason == b"missing")
    );
    assert!(matches!(
        service.call(vec![0; MAX_PAYLOAD + 1], WAIT, &cancel),
        Err(Error::TooLarge)
    ));
    let response = service.call(vec![42; MAX_PAYLOAD], WAIT, &cancel).unwrap();
    assert_eq!(response.len(), MAX_PAYLOAD + 8);
    assert_eq!(response[..8], 2u64.to_le_bytes());
    assert!(response[8..].iter().all(|b| *b == 42));
    drop(service);

    assert!(matches!(open("outdated", None), Err(Error::Incompatible)));
    assert!(matches!(
        open("no-capabilities", None),
        Err(Error::Incompatible)
    ));
    let before = Instant::now();
    assert!(matches!(open("no-hello", None), Err(Error::Timeout)));
    assert!(matches!(
        open("blocked", None)
            .unwrap()
            .call(vec![1; MAX_PAYLOAD], SHORT, &cancel),
        Err(Error::Timeout)
    ));
    assert!(before.elapsed() < WAIT);

    for mode in ["disconnect", "bad-id", "oversized", "excess"] {
        let mut service = open(mode, None).unwrap();
        let failed = service.call(vec![1], WAIT, &cancel);
        match mode {
            "disconnect" | "oversized" => assert!(matches!(failed, Err(Error::Io(_)))),
            "bad-id" => assert!(matches!(failed, Err(Error::Invalid))),
            _ => assert!(matches!(failed, Err(Error::TooLarge))),
        }
        assert!(matches!(
            service.call(vec![2], WAIT, &cancel),
            Err(Error::Closed)
        ));
    }

    let directory = tempfile::tempdir().unwrap();
    let marker = directory.path().join("cancelled");
    let mut service = open("cancel", Some(&marker)).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(SHORT);
            cancel.store(true, Ordering::Release);
        });
        assert!(matches!(
            service.call(vec![1], WAIT, &cancel),
            Err(Error::Cancelled)
        ));
    });
    assert_eq!(std::fs::read(marker).unwrap(), b"received");
    println!("component transport verified");
    fixture_releases();
}

/// 该测试进程本身充当随测试构建而受信的制品。只向夹具暴露编译时清单入口。
fn fixtures(binary: &[u8]) -> &'static str {
    use inlay_components::current_system;
    use sha2::{Digest, Sha256};
    static FIXTURES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FIXTURES.get_or_init(|| {
        let mut text = String::from("inlay-component-catalog-v1\ninlay-fixture\n");
        let digest = format!("{:x}", Sha256::digest(binary));
        for release in 1..=4 {
            text.push_str(&format!(
                "{}:{release}.0.0:0.0.0:99.0.0:2:7:7:{}:{digest}\n",
                current_system(),
                binary.len()
            ));
        }
        text
    })
}

fn catalog(first: &str, last: &str, binary: &[u8]) -> inlay_components::Catalog<'static> {
    use inlay_components::{Catalog, Requirement};
    let allow =
        Requirement::framed("inlay-fixture", first, last, Offer::new(1, 5, 1).unwrap()).unwrap();
    Catalog::embedded(allow, fixtures(binary)).unwrap()
}

fn fixture_releases() {
    use inlay_components::{Activation, Cache, Catalog, FetchError, LaunchError, Requirement};
    let path = std::env::current_exe().unwrap();
    let binary = std::fs::read(&path).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data");
    let cache = Cache::new(Some(root.clone()));
    let cancel = AtomicBool::new(false);
    let enabled = || Activation {
        installed: &[],
        channels: "official=https://components.invalid",
        timeout: WAIT,
        cancelled: &cancel,
    };
    let offline = || Activation {
        channels: "",
        ..enabled()
    };
    let absent = |_: &str, _: u64, _: Duration, _: &AtomicBool| -> Result<Vec<u8>, ()> {
        panic!("离线激活不能下载")
    };
    let first = catalog("1.0.0", "1.0.0", &binary);
    assert!(!root.exists());
    let mut downloads = Vec::new();
    let mut fetch = |url: &str, size: u64, left: Duration, _: &AtomicBool| {
        assert_eq!(size, binary.len() as u64);
        assert!(left <= WAIT);
        downloads.push(url.to_owned());
        Ok::<_, ()>(binary.clone())
    };
    let mut opened = cache.connect(&first, enabled(), &mut fetch).unwrap();
    assert_eq!(opened.version(), "1.0.0");
    assert_eq!(opened.protocol_version(), 5);
    assert!(opened.cache_error.is_none() && opened.fallback.is_none());
    let reply = opened.call(b"opened".to_vec(), WAIT, &cancel).unwrap();
    assert_eq!(&reply[8..], b"opened");
    drop(opened);
    // 同一组件改为随包安装，启动协议保持一致。已有缓存和下载渠道都不能替代安装包。
    let allow = Requirement::framed(
        "inlay-fixture",
        "1.0.0",
        "1.0.0",
        Offer::new(1, 5, 1).unwrap(),
    )
    .unwrap()
    .bundled();
    let bundled = Catalog::embedded(allow, fixtures(&binary)).unwrap();
    assert!(matches!(
        cache.connect(&bundled, enabled(), absent),
        Err(LaunchError::Fetch(FetchError::Unavailable))
    ));
    let bundled_name = format!("inlay-fixture{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(dir.path().join(bundled_name), &binary).unwrap();
    let mut packaged = cache
        .connect(
            &bundled,
            Activation {
                installed: &[dir.path().to_owned()],
                ..enabled()
            },
            absent,
        )
        .unwrap();
    assert_eq!(
        packaged.call(b"test".to_vec(), WAIT, &cancel).unwrap()[8..],
        *b"test"
    );
    drop(packaged);
    let upgrades = catalog("1.0.0", "2.0.0", &binary);
    let list = root
        .join("components/inlay-fixture")
        .join(inlay_components::current_system());
    let first_file = std::fs::read_dir(&list)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(first_file.extension().unwrap(), "bin");
    // 2.0.0 的摘要正确，但握手不兼容。只允许退回有权使用的 1.0.0，不保留失败版本。
    let old = cache.connect(&upgrades, enabled(), &mut fetch).unwrap();
    assert!(
        matches!(&old.fallback, Some((version,LaunchError::Handshake(Error::Incompatible))) if version=="2.0.0")
    );
    assert_eq!(old.version(), "1.0.0");
    drop(old);
    assert_eq!(
        downloads,
        ["1.0.0", "2.0.0"].map(|version| format!(
            "https://components.invalid/inlay-fixture-{version}-{}",
            inlay_components::current_system()
        ))
    );
    assert_eq!(std::fs::read_dir(&list).unwrap().count(), 1);
    let bad = |_: &str, _: u64, _: Duration, _: &AtomicBool| Ok::<_, ()>(vec![0]);
    let previous = cache.connect(&upgrades, enabled(), bad).unwrap();
    assert!(matches!(
        previous.fallback,
        Some((_, LaunchError::Fetch(FetchError::Invalid)))
    ));
    drop(previous);
    let no_previous = catalog("2.0.0", "2.0.0", &binary);
    assert!(matches!(
        cache.connect(&no_previous, offline(), absent),
        Err(LaunchError::Fetch(FetchError::Unavailable))
    ));
    // 更高版本已握手后，发送有副作用的请求时失联，不能改用历史版本再次发送。
    let available = catalog("1.0.0", "3.0.0", &binary);
    let mut active = cache
        .connect(&available, enabled(), |_, _, _, _| {
            Ok::<_, ()>(binary.clone())
        })
        .unwrap();
    assert_eq!(active.version(), "3.0.0");
    assert!(matches!(
        active.call(vec![8], WAIT, &cancel),
        Err(Error::Io(_))
    ));
    assert!(matches!(
        active.call(vec![8], WAIT, &cancel),
        Err(Error::Closed)
    ));
    drop(active);
    let pinned = available.pin("1.0.0").unwrap();
    let mut restored = cache.connect(&pinned, offline(), absent).unwrap();
    assert_eq!(restored.version(), "1.0.0");
    assert!(restored.fallback.is_none());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(SHORT);
            cancel.store(true, Ordering::Release);
        });
        assert!(matches!(
            restored.call(b"request-cancel".to_vec(), WAIT, &cancel),
            Err(Error::Cancelled)
        ));
    });
    cancel.store(false, Ordering::Release);
    assert!(matches!(
        restored.call(vec![1], WAIT, &cancel),
        Err(Error::Closed)
    ));
    drop(restored);
    std::fs::write(&first_file, b"corrupt").unwrap();
    assert!(matches!(
        cache.connect(&pinned, offline(), absent),
        Err(LaunchError::Fetch(FetchError::Unavailable))
    ));
    // 离线安装从选择的目录取字节，使用独立的可执行副本，原目录不可执行也可用。
    let installed = dir.path().join("offline");
    std::fs::create_dir(&installed).unwrap();
    let name = format!(
        "inlay-fixture-1.0.0-{}{}",
        inlay_components::current_system(),
        std::env::consts::EXE_SUFFIX
    );
    std::fs::write(installed.join(name), &binary).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, PermissionsExt},
        };
        let locked = dir.path().join("read-only");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        // 具有写入任意目录权限的测试账户无法模拟只读缓存。
        if std::fs::create_dir(locked.join("probe")).is_err() {
            let cache = Cache::new(Some(locked.clone()));
            let mut active = cache
                .connect(
                    &upgrades,
                    Activation {
                        installed: std::slice::from_ref(&installed),
                        ..offline()
                    },
                    absent,
                )
                .unwrap();
            assert_eq!(active.version(), "1.0.0");
            assert!(active.fallback.is_some());
            assert!(active.cache_error.is_some());
            let path = active.call(b"staged-path".to_vec(), WAIT, &cancel).unwrap();
            let exe = std::path::Path::new(std::ffi::OsStr::from_bytes(&path));
            let stage = exe.parent().unwrap();
            let mode = |p: &std::path::Path| p.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(stage), 0o700);
            assert_eq!(mode(exe), 0o500);
            assert_eq!(std::fs::read(exe).unwrap(), binary);
            let parent = stage.parent().unwrap().metadata().unwrap();
            let system = std::env::temp_dir().metadata().unwrap();
            assert_eq!((parent.dev(), parent.ino()), (system.dev(), system.ino()));
            drop(active);
            assert!(!stage.exists());
            assert!(std::fs::read_dir(&locked).unwrap().next().is_none());
        }
        std::fs::set_permissions(locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let from_dir = cache
        .connect(
            &pinned,
            Activation {
                installed: &[installed],
                ..offline()
            },
            absent,
        )
        .unwrap();
    drop(from_dir);
    assert_eq!(std::fs::read(first_file).unwrap(), binary);
    assert_eq!(std::fs::read_dir(&list).unwrap().count(), 2);
    // 明确取消后，即使有兼容旧版本也不再启动。等待握手也可取消。
    let hanging = catalog("1.0.0", "4.0.0", &binary);
    let start = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(SHORT);
            cancel.store(true, Ordering::Release);
        });
        assert!(matches!(
            cache.connect(&hanging, enabled(), |_, _, _, _| Ok::<_, ()>(
                binary.clone()
            )),
            Err(LaunchError::Cancelled)
        ));
    });
    assert!(start.elapsed() < WAIT);
    assert!(matches!(
        cache.connect(&hanging, enabled(), absent),
        Err(LaunchError::Cancelled)
    ));
    assert_eq!(std::fs::read_dir(&list).unwrap().count(), 2);
    println!("component install, rollback and cancellation verified");
}
