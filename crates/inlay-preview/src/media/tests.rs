use std::path::Path;

use super::{
    MediaKind, bgra_to_rgba_scaled, fit_size, format_label, is_media, is_media_url, kind_of,
};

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

#[test]
fn fit_size_preserves_aspect_without_upscaling() {
    assert_eq!(fit_size(1920, 1080, 960, 540), (960, 540));
    assert_eq!(fit_size(800, 600, 1920, 1080), (800, 600));
    assert_eq!(fit_size(3840, 2160, 3840, 2160), (1920, 1080));
}

#[test]
fn bgra_to_rgba_converts_rotates_and_scales() {
    // 2x1 BGRA: 左为红 (B=0,G=0,R=255,A=0)，右为蓝 (B=255,G=0,R=0,A=128)
    let src = [0, 0, 255, 0, 255, 0, 0, 128];
    let direct = bgra_to_rgba_scaled(&src, 2, 1, 8, 2, 1, 0);
    assert_eq!(direct.width, 2);
    assert_eq!(direct.height, 1);
    assert_eq!(direct.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);

    // 顺时针旋转 90 度：2x1 变成 1x2，上为红，下为蓝。
    let rot90 = bgra_to_rgba_scaled(&src, 2, 1, 8, 1, 2, 90);
    assert_eq!(rot90.width, 1);
    assert_eq!(rot90.height, 2);
    assert_eq!(rot90.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);

    // 顺时针旋转 180 度：左蓝右红。
    let rot180 = bgra_to_rgba_scaled(&src, 2, 1, 8, 2, 1, 180);
    assert_eq!(rot180.rgba, vec![0, 0, 255, 255, 255, 0, 0, 255]);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_audio_player_and_invalid_file() {
    use super::{Player, first_frame, supported};
    assert!(supported());

    // 构造一个 0.2 秒的 8kHz 单声道 16-bit PCM WAV 文件。
    let sample_rate: u32 = 8000;
    let num_samples: u32 = 1600;
    let data_bytes = num_samples * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.resize(44 + data_bytes as usize, 0);

    let dir = std::env::temp_dir().join(format!("inlay-media-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav_path = dir.join("tone.wav");
    std::fs::write(&wav_path, &wav).unwrap();

    let (info, frame) = first_frame(&wav_path, 320, 180).unwrap();
    assert_eq!(info.kind, MediaKind::Audio);
    assert!(info.has_audio);
    assert!(!info.has_video);
    assert!(info.duration_secs > 0.1);
    assert!(frame.is_none());

    let (mut player, info, _) = Player::open(&wav_path, 0.5, true, 1.0, false).unwrap();
    assert_eq!(info.kind, MediaKind::Audio);
    let (snap, _) = player.poll(320, 180);
    assert!(!snap.playing);
    player.set_volume(0.8);
    player.set_muted(true);
    player.set_rate(1.5);
    player.set_looping(true);
    player.play();
    let (snap2, _) = player.poll(320, 180);
    assert!(snap2.playing);
    player.pause();
    player.seek(0.05);
    drop(player);

    // 损坏的文件应返回 Err 而不 panic。
    let bad_path = dir.join("broken.mp4");
    std::fs::write(&bad_path, b"not a valid mp4").unwrap();
    assert!(Player::open(&bad_path, 1.0, false, 1.0, false).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}
