//! 远端服务的组件适配。清单和本机缓存行为见 `inlay-components` 的测试。
use super::*;
use sha2::{Digest, Sha256};

#[test]
fn deployment_is_lazy_and_never_uses_an_unlisted_developer_binary_in_release_builds() {
    let temp = tempfile::tempdir().unwrap();
    let dirs = [temp.path().to_owned()];
    let file = temp.path().join("inlay-server-Linux-x86_64");
    let text = format!("Linux-x86_64:3:{:x}", Sha256::digest(b"new"));
    std::fs::write(&file, b"old").unwrap();
    let programs = catalog(Some(&text), true, &dirs, None, "");
    assert_eq!(programs.len(), 1);
    assert_eq!(programs[0].system, "Linux-x86_64");
    assert_eq!(programs[0].size, 3);
    assert!((programs[0].fetch)().is_err());
    assert_eq!(catalog(None, false, &dirs, None, "").len(), 1);
    assert!(catalog(None, true, &dirs, None, "").is_empty());
    for invalid in ["", "broken"] {
        assert!(catalog(Some(invalid), false, &dirs, None, "").is_empty());
    }
    std::fs::write(&file, b"new").unwrap();
    assert_eq!((programs[0].fetch)().unwrap(), b"new");
}

#[test]
fn ssh_deployment_requires_the_exact_host_release_and_ignores_framed_catalogs() {
    use inlay_components::Protocol;

    let temp = tempfile::tempdir().unwrap();
    let dirs = [temp.path().to_owned()];
    let name = "inlay-server-Linux-x86_64";
    std::fs::write(temp.path().join(name), b"old").unwrap();
    let digest = format!("{:x}", Sha256::digest(b"new"));
    let other = format!(
        "inlay-component-catalog-v1\ninlay-server\nLinux-x86_64:1.9.0:0.0.0:99.0.0:1:7:7:3:{digest}\n"
    );
    for release in [true, false] {
        assert!(catalog(Some(&other), release, &dirs, None, "").is_empty());
    }
    let manifest = format!("Linux-x86_64:3:{digest}");
    let server = parse_manifest(SERVER, &manifest).unwrap().remove(0);
    let version = inlay_version::VERSION;
    assert_eq!(server.component().version(), version);
    assert_eq!(
        server.component().protocol(),
        Protocol::Remote(PROTOCOL_VERSION)
    );
    assert_eq!(
        server.urls("official=https://components.invalid"),
        [format!(
            "https://components.invalid/inlay-server-{version}-Linux-x86_64"
        )]
    );
    let servers = catalog(Some(&manifest), true, &dirs, Some(temp.path()), "");
    assert!((servers[0].fetch)().is_err());
    std::fs::write(temp.path().join(name), b"new").unwrap();
    assert_eq!((servers[0].fetch)().unwrap(), b"new");
}

#[test]
fn server_download_falls_back_when_primary_is_invalid_or_unavailable() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let payload = b"valid-inlay-server-binary".to_vec();
    let text = format!(
        "Linux-x86_64:{}:{:x}",
        payload.len(),
        Sha256::digest(&payload)
    );
    let listed = parse_manifest(SERVER, &text).unwrap().remove(0);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let expected_len = payload.len();
    let expected_body = payload.clone();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = [0u8; 1024];
            let n = stream.read(&mut req).unwrap();
            let text = String::from_utf8_lossy(&req[..n]);
            let first_line = text.lines().next().unwrap_or_default();
            if first_line.contains("/bad/") {
                let wrong = vec![b'x'; expected_len];
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    wrong.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&wrong);
            } else {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    expected_body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&expected_body);
            }
        }
    });

    let urls = vec![
        format!("http://{addr}/bad/inlay-server"),
        format!("http://{addr}/good/inlay-server"),
    ];
    let got = acquire(&Cache::default(), &listed, &[], &urls).unwrap();
    assert_eq!(got, payload);
    server.join().unwrap();
}
