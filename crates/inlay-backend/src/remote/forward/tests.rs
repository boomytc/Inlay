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
