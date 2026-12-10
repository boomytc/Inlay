//! 图片、SVG 与音视频差异的端到端测试：
//! - 位图并排 / 卷帘 / 叠图切换、共同画布同比例居中对齐、联动缩放平移、新增/删除单侧显示
//! - SVG 默认文本源码差异 + 顶栏一键切换视觉对比 + 异常 SVG 容错
//! - 音视频独立差异左右单活互斥 + 顶栏同步播放（同步启停/Seek，默认仅右栏出声防叠音）
//! - 合并差异内嵌图片/SVG/音视频、滚轮不劫持列表滚动、音视频点击单活与滚出视口自动暂停、段头一键打开独立标签
//! - Git LFS 未拉取指针提示与已拉取实体自动加载、远端仓库按需流式下载并预览、文件两两比较 / 标签比较 / `--diff`

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use cpui_render::Rect;
use inlay_editor::diff_view::{ImageDiffMode, LEFT, MediaDiffKind, MediaSideState, RIGHT};

mod combined;
mod image;
mod playback;

use super::*;
use crate::app::DiffTarget;
use crate::app::diff::media::{IMAGE_DIFF_MARGIN, ImageDiffViewport, canvas_metrics};
use crate::app::git::Target as DiffOpenTarget;
use crate::app::git::combined::{Body, CombinedHit};
use crate::app::preview::media::MediaControl;
use crate::app::scroll::ScrollTarget;
use crate::app::snapshot::remote::{loopback, remote_test};
use crate::cli::Diff;

/// 生成指定尺寸与纯色 RGBA 的有效标准 PNG 字节（含合法 PNG 签名、IHDR、未压缩 zlib IDAT 与 IEND），
/// 零额外依赖且真实走完 PNG 解码链路。
fn make_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn adler32(data: &[u8]) -> u32 {
        const MOD: u32 = 65521;
        let (mut s1, mut s2) = (1u32, 0u32);
        for &b in data {
            s1 = (s1 + u32::from(b)) % MOD;
            s2 = (s2 + s1) % MOD;
        }
        (s2 << 16) | s1
    }
    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut out, b"IHDR", &ihdr);

    let row_bytes = 1 + (width as usize) * 4;
    let mut row = Vec::with_capacity(row_bytes);
    row.push(0); // filter type 0 (None)
    for _ in 0..width {
        row.extend_from_slice(&rgba);
    }
    let mut raw = Vec::with_capacity(row_bytes * (height as usize));
    for _ in 0..height {
        raw.extend_from_slice(&row);
    }
    // 标准 zlib 未压缩存储块（每块至多 65535 字节）+ Adler-32。
    let mut zlib = vec![0x78, 0x01];
    let mut pos = 0;
    while pos < raw.len() || pos == 0 {
        let end = (pos + 65535).min(raw.len());
        let block = &raw[pos..end];
        let is_last = u8::from(end == raw.len());
        zlib.push(is_last);
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
        pos = end;
        if end == raw.len() {
            break;
        }
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    push_chunk(&mut out, b"IDAT", &zlib);
    push_chunk(&mut out, b"IEND", &[]);
    out
}

/// 生成指定时长的有效 PCM WAV 字节。
fn make_wav(secs: f32) -> Vec<u8> {
    let sample_rate: u32 = 8000;
    let num_samples = (sample_rate as f32 * secs).round().max(160.0) as u32;
    let data_bytes = num_samples * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.resize(44 + data_bytes as usize, 0);
    wav
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@example.com")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@example.com")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn init_repo(dir: &Path) {
    git(dir, &["init", "-b", "main"]);
    git(dir, &["config", "user.name", "Tester"]);
    git(dir, &["config", "user.email", "tester@example.com"]);
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cond()
}
