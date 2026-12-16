//! 目录本身决定哪些旧版本仍可回退，安装目录不能扩大授权。
use super::*;
use ed25519_dalek::{Signer, SigningKey};

fn requirement() -> Requirement {
    Requirement::framed(
        "inlay-fixture",
        "1.1.0",
        "1.13.0",
        Offer::new(2, 5, 3).unwrap(),
    )
    .unwrap()
}

fn release(version: &str) -> String {
    format!(
        "{}:{version}:0.0.0:99.0.0:3:7:7:1:{}\n",
        current_system(),
        "a".repeat(64)
    )
}

#[test]
fn independent_component_versions_are_ordered_numerically_and_bounded() {
    let other_platform = release("1.12.0").replace(&current_system(), "Other-x86_64");
    let incompatible_host = release("1.13.0").replace(":0.0.0:", ":98.0.1:");
    let incompatible_protocol = release("1.11.0").replace(":3:7:7:", ":7:9:3:");
    let missing_capability = release("1.11.1").replace(":3:7:7:", ":3:7:1:");
    let text = format!(
        "{HEADER}\ninlay-fixture\n{other_platform}{incompatible_host}{incompatible_protocol}{missing_capability}{}{}{}{}",
        release("1.9.3"),
        release("1.10.2"),
        release("1.0.9"),
        release("1.14.0")
    );
    let c = Catalog::parse(requirement(), &text).unwrap();
    let found: Vec<_> = c
        .compatible()
        .map(|artifact| artifact.component().version())
        .collect();
    assert_eq!(found, ["1.10.2", "1.9.3"]);
    assert_eq!(c.releases[0].required, Offer::new(3, 5, 3).unwrap());
    assert_eq!(c.pin("1.9.3").unwrap().releases.len(), 1);
    assert!(matches!(
        Catalog::parse(requirement(), &text).unwrap().pin("1.13.0"),
        Err(CatalogError::Incompatible)
    ));
}

#[test]
fn catalog_signature_covers_host_protocol_platform_and_entire_rollback_set() {
    let key = SigningKey::from_bytes(&[19; 32]);
    let public = key.verifying_key();
    let text = format!(
        "{HEADER}\ninlay-fixture\n{}{}",
        release("1.9.0"),
        release("1.8.0")
    );
    let signature = key.sign(text.as_bytes()).to_bytes();
    let verify = |body: &str| {
        Catalog::verify(requirement(), body, &signature, &public).map(|c| c.releases.len())
    };
    assert_eq!(verify(&text), Ok(2));
    for edited in [
        text.replace(":0.0.0:", ":0.0.9:"),
        text.replace(":3:7:7:", ":3:7:3:"),
        text.replace(&current_system(), "Other-arm64"),
        text.replace("1.8.0", "1.8.1"),
        text.replace("inlay-fixture", "inlay-pty"),
        text.replace(&release("1.8.0"), ""),
    ] {
        assert_eq!(verify(&edited), Err(CatalogError::Untrusted));
    }
    let wrong = SigningKey::from_bytes(&[20; 32]).verifying_key();
    assert!(matches!(
        Catalog::verify(requirement(), &text, &signature, &wrong),
        Err(CatalogError::Untrusted)
    ));
}

#[test]
fn malformed_duplicate_and_cross_protocol_catalogs_fail_closed() {
    for name in [
        "inlay-pty",
        "inlay-PTY",
        "inlay-server",
        "inlay-",
        "other",
        "inlay-../name",
    ] {
        assert!(
            Requirement::framed(name, "1.0.0", "2.0.0", Offer::new(1, 2, 1).unwrap()).is_none()
        );
    }
    let template = format!("{HEADER}\ninlay-fixture\n{}", release("1.5.0"));
    for edited in [
        template.replace(":3:7:7:", ":8:7:7:"),
        template.replace("1.5.0", "../2.0.0"),
        template.replace("1.5.0", "+1.5.0"),
        template.replace("1.5.0", "1.5.0.1"),
        template.replace("99.0.0", "0.x.0"),
        template.replace(&"a".repeat(64), "abc"),
        template.replace(":7:1:", ":7:0:"),
        format!("{template}{}", release("1.05.0")),
        format!("{template}{}", release("1.6.0").repeat(MAX_RECORDS)),
        "x".repeat(MAX_MANIFEST + 1),
    ] {
        assert!(matches!(
            Catalog::parse(requirement(), &edited),
            Err(CatalogError::Invalid)
        ));
    }
    assert!(matches!(
        Catalog::parse(
            requirement(),
            &template.replace("inlay-fixture", "inlay-server")
        ),
        Err(CatalogError::Untrusted)
    ));
}
