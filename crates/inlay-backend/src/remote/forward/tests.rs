//! 端口转发的测试：本机端口的选择。

use super::*;

/// 整个断言期间都持有监听器，避免释放后再绑定时与其他进程争抢端口。
#[test]
fn a_busy_port_is_replaced_by_a_free_one() {
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let taken = busy.local_addr().unwrap().port();
    let replacement = free_port(taken).unwrap();
    assert_ne!(replacement, 0);
    assert_ne!(replacement, taken);
}

#[test]
fn port_selection_keeps_a_free_preference_and_rejects_exhaustion() {
    assert_eq!(choose_port(8000, Ok).unwrap(), 8000);
    let fallback = choose_port(8000, |port| match port {
        8000 => Err(io::ErrorKind::AddrInUse.into()),
        0 => Ok(9000),
        _ => panic!("unexpected probe {port}"),
    });
    assert_eq!(fallback.unwrap(), 9000);
    let exhausted = choose_port(8000, |_| Err(io::ErrorKind::AddrInUse.into()));
    assert_eq!(exhausted.unwrap_err().kind(), io::ErrorKind::AddrInUse);
}

#[cfg(feature = "test-support")]
#[test]
fn services_reject_non_loopback_replies_and_stale_sessions() {
    use crate::remote::{Connection, register_builtin, serve};
    register_builtin("listening", |_, output| {
        output.write_all(b"outside.invalid")
    });
    let (requests, to_server) = io::pipe().unwrap();
    let (replies, from_server) = io::pipe().unwrap();
    thread::spawn(move || {
        let _ = serve(requests, from_server);
    });
    let target = Target::new("invalid-loopback-probe").unwrap();
    let session = registry::publish(
        target.clone(),
        Connection::over(replies, to_server).unwrap(),
    );
    let forward = |host| {
        forward_port(&session, host, 8080, false, Ssh::default(), &|_| {
            panic!("unexpected ssh")
        })
    };
    assert_eq!(
        forward("outside.invalid").unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        forward("localhost").unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert!(loopback_listening(&session, 8080, &|| false).is_err());
    registry::disconnect(&target);
    assert_eq!(
        forward("localhost").unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
}
