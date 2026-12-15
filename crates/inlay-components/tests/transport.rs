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
}
