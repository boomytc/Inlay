use std::path::Path;

use super::{MediaKind, format_label, is_media, is_media_url, kind_of};

#[test]
fn extension_and_url_detection() {
    assert_eq!(kind_of(Path::new("demo.mp4")), Some(MediaKind::Video));
    assert_eq!(kind_of(Path::new("DEMO.MOV")), Some(MediaKind::Video));
    assert_eq!(kind_of(Path::new("clip.mkv")), Some(MediaKind::Video));
    assert_eq!(kind_of(Path::new("clip.webm")), Some(MediaKind::Video));
    assert_eq!(kind_of(Path::new("clip.m4v")), Some(MediaKind::Video));
    assert_eq!(kind_of(Path::new("clip.AVI")), Some(MediaKind::Video));
    assert!(is_media(Path::new("clip.avi")));

    assert_eq!(kind_of(Path::new("song.mp3")), Some(MediaKind::Audio));
    assert_eq!(kind_of(Path::new("song.WAV")), Some(MediaKind::Audio));
    assert_eq!(kind_of(Path::new("song.m4a")), Some(MediaKind::Audio));
    assert_eq!(kind_of(Path::new("song.flac")), Some(MediaKind::Audio));
    assert_eq!(kind_of(Path::new("song.ogg")), Some(MediaKind::Audio));

    assert_eq!(kind_of(Path::new("pic.png")), None);
    assert!(!is_media(Path::new("README.md")));
    assert_eq!(format_label(Path::new("a.mp4")), Some("MP4"));
    assert_eq!(format_label(Path::new("a.webm")), Some("WebM"));
    assert_eq!(format_label(Path::new("a.avi")), Some("AVI"));
    assert_eq!(format_label(Path::new("a.flac")), Some("FLAC"));

    assert_eq!(
        is_media_url("assets/demo.mp4?raw=1#t=5"),
        Some(MediaKind::Video)
    );
    assert_eq!(
        is_media_url("assets/legacy.avi?download=1"),
        Some(MediaKind::Video)
    );
    assert_eq!(
        is_media_url("https://example.com/audio/track.ogg#section"),
        Some(MediaKind::Audio)
    );
    assert_eq!(is_media_url("assets/image.png"), None);
}
