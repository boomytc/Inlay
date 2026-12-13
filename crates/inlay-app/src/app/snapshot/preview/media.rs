use super::*;
use crate::app::PlaceholderAction;
#[cfg(unix)]
use crate::app::snapshot::remote::{loopback, remote_test};

#[test]
fn local_audio_offers_external_open_without_starting_a_player() {
    let dir = sample_folder("media-external");
    let path = dir.join("sample.wav");
    std::fs::write(&path, b"RIFF").unwrap();
    let mut app = app_with(&path, false);
    paint(&mut app);
    assert!(matches!(
        app.editor.active().unwrap().unsupported,
        Some(inlay_editor::Unsupported::Media(4))
    ));
    assert!(
        app.hits
            .placeholder
            .iter()
            .any(|(_, a)| *a == PlaceholderAction::OpenWithDefaultApp)
    );
    assert!(!crate::app::editor::compare::tab_comparable(
        app.editor.active().unwrap()
    ));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn remote_media_shows_prompt_without_auto_downloading() {
    let _connections = remote_test();
    let dir = sample_folder("media-remote-prompt").canonicalize().unwrap();
    let local_mp4 = dir.join("demo.mp4");
    std::fs::write(&local_mp4, b"12345678").unwrap();
    let target = loopback("app-remote-media");
    let remote_root = inlay_backend::virtual_path(&target, dir.as_os_str().as_encoded_bytes());
    let remote_mp4 = remote_root.join("demo.mp4");

    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.open_folder(&remote_root);
    app.open_path(&remote_mp4);
    paint(&mut app);
    assert!(matches!(
        app.editor.active().unwrap().unsupported,
        Some(inlay_editor::Unsupported::Media(8))
    ));
    assert_eq!(
        app.hits
            .placeholder
            .iter()
            .map(|(_, a)| *a)
            .collect::<Vec<_>>(),
        [PlaceholderAction::Download]
    );
    let _ = std::fs::remove_dir_all(&dir);
}
