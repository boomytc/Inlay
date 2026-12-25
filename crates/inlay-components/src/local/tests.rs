//! 使用测试公钥核验最终制品。位置、应用版本或制品内容改变后都不能继续使用签名。

use super::*;
use crate::protocol;
use ed25519_dalek::{Signer, SigningKey};

#[test]
fn release_enforces_signature_and_ignores_helper_override() {
    let directory = tempfile::tempdir().unwrap();
    let mut install = Bundled {
        bin: directory.path().into(),
        resources: directory.path().into(),
        system: "Darwin-arm64".into(),
        dev_pty_arg: Some("--dev-pty"),
    };
    let pty = Component::terminal(11);
    let path = install
        .bin
        .join(format!("inlay-pty{}", std::env::consts::EXE_SUFFIX));
    let outside = install.bin.join("other");
    std::fs::write(&path, b"helper").unwrap();
    let signing = SigningKey::from_bytes(&[42; 32]);
    let hex = signing
        .verifying_key()
        .to_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let key = Some(hex.as_str());
    assert_eq!(
        install.resolve(pty, None, Some(outside.clone())).unwrap(),
        outside
    );
    let dev = install.terminal_command(pty, None, None).unwrap();
    assert_eq!(dev.get_program(), std::env::current_exe().unwrap());
    assert_eq!(dev.get_args().next().unwrap(), "--dev-pty");
    let explicit = install
        .terminal_command(pty, None, Some(outside.clone()))
        .unwrap();
    assert_eq!(explicit.get_program(), outside);
    assert!(install.terminal_command(pty, key, None).is_err());

    let (item, _) = Artifact::from_file(pty, &install.system, &path).unwrap();
    let contract = Component {
        version: "0.1.012",
        ..pty
    };
    let (fixture, _) = Artifact::from_file(contract, &install.system, &path).unwrap();
    assert_eq!(
        message(&fixture),
        include_bytes!("../../tests/terminal-envelope.txt")
    );
    let signature = signing.sign(&message(&item));
    let sidecar = install.resources.join("inlay-pty.sig");
    std::fs::write(&sidecar, signature.to_bytes()).unwrap();
    assert_eq!(install.resolve(pty, key, Some(outside)).unwrap(), path);
    assert!(install.resolve(pty, Some(""), None).is_err());
    assert!(install.resolve(Component::server(3), key, None).is_err());
    let wrong_version = Component {
        version: "old",
        ..pty
    };
    assert!(install.resolve(wrong_version, key, None).is_err());
    install.system = "Windows-x86_64".into();
    assert!(install.resolve(pty, key, None).is_err());
    install.system = "Darwin-arm64".into();
    std::fs::write(&path, b"HELPER").unwrap();
    assert!(install.resolve(pty, key, None).is_err());
    std::fs::write(&path, b"helper").unwrap();
    std::fs::write(&sidecar, b"partial").unwrap();
    assert!(install.resolve(pty, key, None).is_err());
}

#[test]
fn targets_use_release_names() {
    assert_eq!(system("macos", "aarch64"), "Darwin-arm64");
    assert_eq!(system("macos", "x86_64"), "Darwin-x86_64");
    assert_eq!(system("linux", "aarch64"), "Linux-aarch64");
    assert_eq!(system("windows", "x86_64"), "Windows-x86_64");
}

#[test]
fn a_new_component_must_not_reuse_a_specialized_protocol_identity() {
    let offer = protocol::Offer::new(1, 1, 1).unwrap();
    let bundled = |name| Component::framed(name, "1.0.0", Delivery::Bundled, offer);
    for name in [
        "",
        "inlay-pty",
        "inlay-server",
        "inlay-../other",
        "inlay-..\\other",
        "example-foreign",
    ] {
        assert!(bundled(name).is_none());
    }
    let id = bundled("inlay-example").unwrap();
    assert_eq!(id.name(), "inlay-example");
    assert!(id.accepts(Protocol::Framed(offer)));
    assert!(!id.accepts(Protocol::Remote(1)));
    // 即使拿到制品描述，也不能绕过受信清单与握手，从 PTY 入口启动。
    assert!(Bundled::current().unwrap().resolve(id, None, None).is_err());
}
