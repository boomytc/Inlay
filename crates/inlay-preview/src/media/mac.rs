//! macOS 上用 `AVFoundation`（`AVURLAsset`、`AVAssetImageGenerator`、`AVPlayer` 和
//! `AVPlayerItemVideoOutput`）读取音视频元数据、截取首帧以及控制播放并按帧拉取像素。

#![allow(unsafe_code)] // Objective-C 消息发送、CoreMedia/CoreVideo C 函数调用和像素缓冲锁定

use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool};
use objc2::{Encode, Encoding, RefEncode, class, msg_send};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, kCGColorSpaceSRGB,
};

use super::{MediaInfo, MediaKind, Pixels, PlaybackSnapshot, bgra_to_rgba_scaled, fit_size};

/// `CoreMedia` `CMTime`（`<CoreMedia/CMTime.h>`）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

// SAFETY: 字段顺序和 ABI 与 CoreMedia 的 `CMTime` 一致；结构名使用 `?` 通配以避免不同 SDK 头文件
// 别名差异触发运行时调试校验误报。
unsafe impl Encode for CMTime {
    const ENCODING: Encoding = Encoding::Struct(
        "?",
        &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
    );
}

// SAFETY: `CMTime` 指针编码即指向 `CMTime` 的结构体指针。
unsafe impl RefEncode for CMTime {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

/// CoreGraphics `CGSize` 的 `objc2::Encode` 镜像。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct RawCGSize {
    width: f64,
    height: f64,
}

// SAFETY: `CGSize` 在 64 位 macOS 上由两个 `f64` 组成。
unsafe impl Encode for RawCGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

/// CoreGraphics `CGAffineTransform`（`<CoreGraphics/CGAffineTransform.h>`）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct CGAffineTransform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

// SAFETY: `CGAffineTransform` 字段顺序和 ABI 与 CoreGraphics 一致。
unsafe impl Encode for CGAffineTransform {
    const ENCODING: Encoding = Encoding::Struct(
        "CGAffineTransform",
        &[
            f64::ENCODING,
            f64::ENCODING,
            f64::ENCODING,
            f64::ENCODING,
            f64::ENCODING,
            f64::ENCODING,
        ],
    );
}

/// `CoreVideo` `CVPixelBufferRef` (`^{__CVBuffer=}`) 的不透明指针类型，用于匹配 `objc2` 调试编码校验。
#[repr(C)]
struct CVBuffer {
    _private: [u8; 0],
}

// SAFETY: `CVPixelBufferRef` 在 Objective-C 运行时方法签名中编码为 `^{__CVBuffer=}`。
unsafe impl RefEncode for CVBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CVBuffer", &[]));
}

/// `CoreGraphics` `CGImageRef` (`^{CGImage=}`) 的不透明指针类型，用于匹配 `objc2` 调试编码校验。
#[repr(C)]
struct RawCGImage {
    _private: [u8; 0],
}

// SAFETY: `CGImageRef` 在 Objective-C 运行时方法签名中编码为 `^{CGImage=}`。
unsafe impl RefEncode for RawCGImage {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMTimeMakeWithSeconds(seconds: f64, preferred_timescale: i32) -> CMTime;
    fn CMTimeGetSeconds(time: CMTime) -> f64;
    static kCMTimeZero: CMTime;
    static kCMTimePositiveInfinity: CMTime;
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    fn CACurrentMediaTime() -> f64;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    fn CVPixelBufferLockBaseAddress(pixel_buffer: *mut c_void, lock_flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(pixel_buffer: *mut c_void, unlock_flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(pixel_buffer: *mut c_void) -> *const u8;
    fn CVPixelBufferGetWidth(pixel_buffer: *mut c_void) -> usize;
    fn CVPixelBufferGetHeight(pixel_buffer: *mut c_void) -> usize;
    fn CVPixelBufferGetBytesPerRow(pixel_buffer: *mut c_void) -> usize;
    fn CVPixelBufferRelease(pixel_buffer: *mut c_void);
    static kCVPixelBufferPixelFormatTypeKey: &'static AnyObject;
}

/// `kCVPixelFormatType_32BGRA` (`'BGRA'`)。
const PIXEL_FORMAT_32BGRA: u32 = 0x4247_5241;
/// `kCVPixelBufferLock_ReadOnly`。
const LOCK_READ_ONLY: u64 = 1;

pub(super) fn supported() -> bool {
    true
}

pub(super) fn first_frame(
    path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(MediaInfo, Option<Pixels>), String> {
    autoreleasepool(|_| {
        let asset = load_asset(path)?;
        let (info, _) = inspect_asset(&asset, path)?;
        let frame = if info.has_video {
            capture_first_cgimage(&asset, info.width, info.height, max_width, max_height)
        } else {
            None
        };
        Ok((info, frame))
    })
}

/// macOS 音视频播放器封装。
pub(super) struct Player {
    player: Retained<AnyObject>,
    item: Retained<AnyObject>,
    video_output: Option<Retained<AnyObject>>,
    info: MediaInfo,
    rotation_cw_deg: i32,
    playing: bool,
    ended: bool,
    rate: f32,
    looping: bool,
    pending_seek: Option<f64>,
    pending_seek_frame: bool,
    seek_hold: Option<(f64, std::time::Instant)>,
    last_pts_key: Option<i64>,
}

impl Player {
    pub(super) fn open(
        path: &Path,
        volume: f32,
        muted: bool,
        rate: f32,
        looping: bool,
    ) -> Result<(Player, MediaInfo, Option<Pixels>), String> {
        autoreleasepool(|_| {
            let asset = load_asset(path)?;
            let (info, rotation_cw_deg) = inspect_asset(&asset, path)?;
            // SAFETY: `AVPlayerItem` 与 `AVPlayer` 是 AVFoundation 公开类，返回值判空并由 `Retained` 管理。
            let item: Retained<AnyObject> = unsafe {
                let raw: *mut AnyObject =
                    msg_send![class!(AVPlayerItem), playerItemWithAsset: &*asset];
                Retained::retain(raw)
            }
            .ok_or_else(|| open_failed_msg("failed to create AVPlayerItem"))?;

            let video_output = if info.has_video {
                create_video_output(&item)
            } else {
                None
            };

            // SAFETY: `playerWithPlayerItem:` 返回自动释放的 `AVPlayer`，判空并 retain。
            let player: Retained<AnyObject> = unsafe {
                let raw: *mut AnyObject = msg_send![class!(AVPlayer), playerWithPlayerItem: &*item];
                Retained::retain(raw)
            }
            .ok_or_else(|| open_failed_msg("failed to create AVPlayer"))?;

            // SAFETY: `AVPlayer` 配置音量、静音和播完后暂停行为（`AVPlayerActionAtItemEndPause = 2`）。
            unsafe {
                let () = msg_send![&*player, setVolume: volume];
                let () = msg_send![&*player, setMuted: Bool::new(muted)];
                let () = msg_send![&*player, setActionAtItemEnd: 2isize];
                let () = msg_send![&*player, pause];
            }

            // 读取就绪后的精确时长（某些容器加载前资产时长为 indefinite）。
            let mut info = info;
            let item_duration = read_item_duration(&item);
            if item_duration > 0.0 {
                info.duration_secs = item_duration;
            }

            let first = if info.has_video {
                capture_first_cgimage(
                    &asset,
                    info.width,
                    info.height,
                    super::MAX_FRAME_SIDE,
                    super::MAX_FRAME_SIDE,
                )
            } else {
                None
            };

            Ok((
                Player {
                    player,
                    item,
                    video_output,
                    info,
                    rotation_cw_deg,
                    playing: false,
                    ended: false,
                    rate,
                    looping,
                    pending_seek: None,
                    pending_seek_frame: false,
                    seek_hold: None,
                    last_pts_key: None,
                },
                info,
                first,
            ))
        })
    }

    pub(super) fn play(&mut self) {
        autoreleasepool(|_| {
            let pos = self
                .seek_hold
                .filter(|&(_, until)| std::time::Instant::now() < until)
                .map_or_else(|| self.current_seconds(), |(target, _)| target);
            if self.ended
                || (self.info.duration_secs > 0.0
                    && pos >= (self.info.duration_secs - 0.05).max(0.0))
            {
                self.seek(0.0);
            }
            self.playing = true;
            self.ended = false;
            // SAFETY: 调用 `setRate:` 直接按当前倍速起播，避免 `[player play]` 把倍速重置为 1.0。
            unsafe {
                let () = msg_send![&*self.player, setRate: self.rate];
            }
        });
    }

    pub(super) fn pause(&mut self) {
        autoreleasepool(|_| {
            self.playing = false;
            // SAFETY: `pause` 是 `AVPlayer` 公开方法。
            unsafe {
                let () = msg_send![&*self.player, pause];
            }
        });
    }

    pub(super) fn seek(&mut self, secs: f64) {
        autoreleasepool(|_| {
            let clamped = if self.info.duration_secs > 0.0 {
                secs.clamp(0.0, self.info.duration_secs)
            } else {
                secs.max(0.0)
            };
            self.ended = false;
            self.pending_seek_frame = true;
            self.seek_hold = Some((
                clamped,
                std::time::Instant::now() + std::time::Duration::from_millis(600),
            ));
            self.last_pts_key = None;
            // SAFETY: 读取 `AVPlayerItem.status`，仅当已就绪（1）时才调用 `seekToTime:`，否则记下
            // 待执行位置并在就绪后补发。
            let status: isize = unsafe { msg_send![&*self.item, status] };
            if status != 1 {
                self.pending_seek = Some(clamped);
                return;
            }
            self.pending_seek = None;
            // SAFETY: `CMTimeMakeWithSeconds` 与 `kCMTimeZero` 为 CoreMedia 公开符号；
            // `seekToTime:toleranceBefore:toleranceAfter:` 在内部异步寻址并更新输出队列。
            unsafe {
                let target = CMTimeMakeWithSeconds(clamped, 600);
                let () = msg_send![
                    &*self.player,
                    seekToTime: target,
                    toleranceBefore: kCMTimeZero,
                    toleranceAfter: kCMTimeZero
                ];
            }
        });
    }

    pub(super) fn set_volume(&mut self, volume: f32) {
        autoreleasepool(|_| {
            // SAFETY: `setVolume:` 接受 `float`（`f32`）。
            unsafe {
                let () = msg_send![&*self.player, setVolume: volume];
            }
        });
    }

    pub(super) fn set_muted(&mut self, muted: bool) {
        autoreleasepool(|_| {
            // SAFETY: `setMuted:` 接受 `BOOL`。
            unsafe {
                let () = msg_send![&*self.player, setMuted: Bool::new(muted)];
            }
        });
    }

    pub(super) fn set_rate(&mut self, rate: f32) {
        self.rate = rate;
        if self.playing {
            autoreleasepool(|_| {
                // SAFETY: 仅在播放中同步 `setRate:`，暂停状态下修改 `rate` 会意外开始播放。
                unsafe {
                    let () = msg_send![&*self.player, setRate: rate];
                }
            });
        }
    }

    pub(super) fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub(super) fn poll(
        &mut self,
        max_width: u32,
        max_height: u32,
    ) -> (PlaybackSnapshot, Option<Pixels>) {
        autoreleasepool(|_| {
            // SAFETY: 读取 `AVPlayerItem.status`，若刚进入就绪且有挂起的 Seek 则补发。
            let status: isize = unsafe { msg_send![&*self.item, status] };
            if status == 1
                && let Some(target) = self.pending_seek.take()
            {
                self.seek(target);
            } else if status == 2 {
                self.playing = false;
            }
            let item_duration = read_item_duration(&self.item);
            if item_duration > 0.0 {
                self.info.duration_secs = item_duration;
            }
            let raw_pos = self.current_seconds();
            let mut pos = raw_pos;
            if let Some((target, until)) = self.seek_hold {
                if (raw_pos - target).abs() <= 0.25 || std::time::Instant::now() >= until {
                    self.seek_hold = None;
                } else {
                    pos = target;
                }
            }
            let duration = self.info.duration_secs;
            if self.playing && duration > 0.0 {
                // SAFETY: 读取 `AVPlayer.rate` 判断是否已播放至末尾停住。
                let current_rate: f32 = unsafe { msg_send![&*self.player, rate] };
                if current_rate == 0.0 && pos > 0.0 && pos >= (duration - 0.08).max(0.0) {
                    if self.looping {
                        self.seek(0.0);
                        // SAFETY: 循环重启播放。
                        unsafe {
                            let () = msg_send![&*self.player, setRate: self.rate];
                        }
                        pos = 0.0;
                    } else {
                        self.playing = false;
                        self.ended = true;
                        pos = duration;
                    }
                }
            }

            let frame = self.pull_video_frame(max_width, max_height);
            (
                PlaybackSnapshot {
                    playing: self.playing,
                    ended: self.ended,
                    position_secs: pos,
                    duration_secs: duration,
                },
                frame,
            )
        })
    }

    fn current_seconds(&self) -> f64 {
        // SAFETY: 读取 `AVPlayer.currentTime` 并用 `CMTimeGetSeconds` 换算为秒。
        let secs = unsafe {
            let time: CMTime = msg_send![&*self.player, currentTime];
            CMTimeGetSeconds(time)
        };
        if secs.is_finite() && secs >= 0.0 {
            secs
        } else {
            0.0
        }
    }

    fn pull_video_frame(&mut self, max_width: u32, max_height: u32) -> Option<Pixels> {
        let output = self.video_output.as_ref()?;
        let (dst_w, dst_h) = fit_size(self.info.width, self.info.height, max_width, max_height);

        // SAFETY: 使用 `CACurrentMediaTime` 查询输出对应条目时间，再判断是否到达新像素缓冲；
        // 若正处于暂停态 Seek 后的刷新窗口，也尝试用当前 `item.currentTime` 拉取。
        unsafe {
            let host = CACurrentMediaTime();
            let mut item_time: CMTime = msg_send![&**output, itemTimeForHostTime: host];
            let mut has_new: Bool = msg_send![&**output, hasNewPixelBufferForItemTime: item_time];
            if !has_new.as_bool() && self.pending_seek_frame {
                item_time = msg_send![&*self.item, currentTime];
                has_new = msg_send![&**output, hasNewPixelBufferForItemTime: item_time];
            }
            if !has_new.as_bool() {
                return None;
            }
            let mut display_time = kCMTimeZero;
            let raw_pb: *mut CVBuffer = msg_send![
                &**output,
                copyPixelBufferForItemTime: item_time,
                itemTimeForDisplay: &mut display_time
            ];
            let pb = raw_pb.cast::<c_void>();
            if pb.is_null() {
                return None;
            }
            self.pending_seek_frame = false;
            let pts_key = if display_time.timescale > 0 {
                Some((display_time.value as i128 * 1000 / display_time.timescale as i128) as i64)
            } else {
                None
            };
            if pts_key.is_some() && pts_key == self.last_pts_key && !self.playing {
                CVPixelBufferRelease(pb);
                return None;
            }
            self.last_pts_key = pts_key;

            let lock_rc = CVPixelBufferLockBaseAddress(pb, LOCK_READ_ONLY);
            let pixels = if lock_rc == 0 {
                let base = CVPixelBufferGetBaseAddress(pb);
                let src_w = CVPixelBufferGetWidth(pb) as u32;
                let src_h = CVPixelBufferGetHeight(pb) as u32;
                let stride = CVPixelBufferGetBytesPerRow(pb);
                let out =
                    if !base.is_null() && src_w > 0 && src_h > 0 && stride >= src_w as usize * 4 {
                        let total = (src_h as usize - 1) * stride + src_w as usize * 4;
                        let slice = std::slice::from_raw_parts(base, total);
                        Some(bgra_to_rgba_scaled(
                            slice,
                            src_w,
                            src_h,
                            stride,
                            dst_w,
                            dst_h,
                            self.rotation_cw_deg,
                        ))
                    } else {
                        None
                    };
                CVPixelBufferUnlockBaseAddress(pb, LOCK_READ_ONLY);
                out
            } else {
                None
            };
            CVPixelBufferRelease(pb);
            pixels
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            // SAFETY: 释放前先暂停并解除当前播放项，保证音频硬件通道立即释放。
            unsafe {
                let () = msg_send![&*self.player, pause];
                let nil: *const AnyObject = std::ptr::null();
                let () = msg_send![&*self.player, replaceCurrentItemWithPlayerItem: nil];
            }
        });
    }
}

fn ns_string(text: &str) -> Option<Retained<AnyObject>> {
    // SAFETY: `alloc` + `initWithBytes:length:encoding:`（`NSUTF8StringEncoding = 4`）返回 +1 对象。
    unsafe {
        let obj: *mut AnyObject = msg_send![class!(NSString), alloc];
        let obj: *mut AnyObject = msg_send![
            obj,
            initWithBytes: text.as_ptr().cast::<c_void>(),
            length: text.len(),
            encoding: 4usize
        ];
        Retained::from_raw(obj)
    }
}

fn open_failed_msg(detail: &str) -> String {
    inlay_i18n::t!("preview-media-open-failed", error = detail).to_owned()
}

fn load_asset(path: &Path) -> Result<Retained<AnyObject>, String> {
    let text = path
        .to_str()
        .ok_or_else(|| inlay_i18n::t!("preview-media-unsupported").to_owned())?;
    let ns_path = ns_string(text).ok_or_else(|| open_failed_msg("invalid path"))?;
    // SAFETY: `fileURLWithPath:isDirectory:` 与 `URLAssetWithURL:options:` 为公开类方法。
    unsafe {
        let url: *mut AnyObject =
            msg_send![class!(NSURL), fileURLWithPath: &*ns_path, isDirectory: Bool::NO];
        let Some(url) = Retained::retain(url) else {
            return Err(open_failed_msg("invalid file URL"));
        };
        let nil: *const AnyObject = std::ptr::null();
        let asset: *mut AnyObject =
            msg_send![class!(AVURLAsset), URLAssetWithURL: &*url, options: nil];
        Retained::retain(asset).ok_or_else(|| open_failed_msg("failed to load AVURLAsset"))
    }
}

fn inspect_asset(asset: &AnyObject, path: &Path) -> Result<(MediaInfo, i32), String> {
    let vide = ns_string("vide").ok_or_else(|| open_failed_msg("string alloc failed"))?;
    let soun = ns_string("soun").ok_or_else(|| open_failed_msg("string alloc failed"))?;

    // SAFETY: 查询 `AVAsset` 的可播放性、时长与音视频轨道几何属性。
    unsafe {
        let playable: Bool = msg_send![asset, isPlayable];
        let v_tracks: *mut AnyObject = msg_send![asset, tracksWithMediaType: &*vide];
        let a_tracks: *mut AnyObject = msg_send![asset, tracksWithMediaType: &*soun];
        let v_count: usize = if v_tracks.is_null() {
            0
        } else {
            msg_send![v_tracks, count]
        };
        let a_count: usize = if a_tracks.is_null() {
            0
        } else {
            msg_send![a_tracks, count]
        };
        let has_video = v_count > 0;
        let has_audio = a_count > 0;
        if !playable.as_bool() || (!has_video && !has_audio) {
            return Err(inlay_i18n::t!("preview-media-unsupported").to_owned());
        }

        let dur: CMTime = msg_send![asset, duration];
        let duration_secs = CMTimeGetSeconds(dur);
        let duration_secs = if duration_secs.is_finite() && duration_secs >= 0.0 {
            duration_secs
        } else {
            0.0
        };

        let (width, height, rotation_cw_deg) = if has_video {
            let track: *mut AnyObject = msg_send![v_tracks, objectAtIndex: 0usize];
            if track.is_null() {
                (0, 0, 0)
            } else {
                let nat: RawCGSize = msg_send![track, naturalSize];
                let tx: CGAffineTransform = msg_send![track, preferredTransform];
                let angle = tx.b.atan2(tx.a).to_degrees().round() as i32;
                let rot = ((angle + 45).div_euclid(90) * 90).rem_euclid(360);
                let (nw, nh) = (
                    nat.width.abs().round().max(1.0) as u32,
                    nat.height.abs().round().max(1.0) as u32,
                );
                if rot % 180 == 0 {
                    (nw, nh, rot)
                } else {
                    (nh, nw, rot)
                }
            }
        } else {
            (0, 0, 0)
        };

        let kind = if has_video {
            MediaKind::Video
        } else {
            super::kind_of(path).unwrap_or(MediaKind::Audio)
        };

        Ok((
            MediaInfo {
                kind,
                duration_secs,
                width,
                height,
                has_video,
                has_audio,
            },
            rotation_cw_deg,
        ))
    }
}

fn read_item_duration(item: &AnyObject) -> f64 {
    // SAFETY: 读取 `AVPlayerItem.duration`。
    let secs = unsafe {
        let dur: CMTime = msg_send![item, duration];
        CMTimeGetSeconds(dur)
    };
    if secs.is_finite() && secs > 0.0 {
        secs
    } else {
        0.0
    }
}

fn create_video_output(item: &AnyObject) -> Option<Retained<AnyObject>> {
    // SAFETY: 构造只含 `kCVPixelBufferPixelFormatTypeKey = kCVPixelFormatType_32BGRA` 的属性字典并
    // 挂到 `AVPlayerItem`。
    unsafe {
        let num: *mut AnyObject =
            msg_send![class!(NSNumber), numberWithUnsignedInt: PIXEL_FORMAT_32BGRA];
        let num = Retained::retain(num)?;
        let key: &AnyObject = kCVPixelBufferPixelFormatTypeKey;
        let dict: *mut AnyObject = msg_send![
            class!(NSDictionary),
            dictionaryWithObject: &*num,
            forKey: key
        ];
        let dict = Retained::retain(dict)?;
        let alloc: *mut AnyObject = msg_send![class!(AVPlayerItemVideoOutput), alloc];
        let out: *mut AnyObject = msg_send![alloc, initWithPixelBufferAttributes: &*dict];
        let out = Retained::from_raw(out)?;
        let () = msg_send![item, addOutput: &*out];
        Some(out)
    }
}

fn capture_first_cgimage(
    asset: &AnyObject,
    src_w: u32,
    src_h: u32,
    max_width: u32,
    max_height: u32,
) -> Option<Pixels> {
    let (dst_w, dst_h) = fit_size(src_w, src_h, max_width, max_height);
    // SAFETY: 使用 `AVAssetImageGenerator` 按旋转修正提取第 0 秒附近首帧并绘制到 sRGB RGBA 位图。
    unsafe {
        let generator: *mut AnyObject =
            msg_send![class!(AVAssetImageGenerator), assetImageGeneratorWithAsset: asset];
        let generator = Retained::retain(generator)?;
        let () = msg_send![&*generator, setAppliesPreferredTrackTransform: Bool::YES];
        let () = msg_send![
            &*generator,
            setMaximumSize: RawCGSize {
                width: f64::from(dst_w),
                height: f64::from(dst_h),
            }
        ];
        let () = msg_send![&*generator, setRequestedTimeToleranceBefore: kCMTimeZero];
        let () = msg_send![
            &*generator,
            setRequestedTimeToleranceAfter: kCMTimePositiveInfinity
        ];
        let mut actual = kCMTimeZero;
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let raw_img: *mut RawCGImage = msg_send![
            &*generator,
            copyCGImageAtTime: kCMTimeZero,
            actualTime: &mut actual,
            error: &mut error
        ];
        let img: CFRetained<CGImage> = CFRetained::from_raw(NonNull::new(raw_img.cast())?);
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?;
        let len = (dst_w as usize)
            .checked_mul(dst_h as usize)?
            .checked_mul(4)?;
        let mut rgba = vec![0u8; len];
        let context = CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            dst_w as usize,
            dst_h as usize,
            8,
            dst_w as usize * 4,
            Some(&space),
            CGImageAlphaInfo::NoneSkipLast.0,
        )?;
        let rect = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(f64::from(dst_w), f64::from(dst_h)),
        );
        CGContext::draw_image(Some(&context), rect, Some(&img));
        CGContext::flush(Some(&context));
        drop(context);
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Some(Pixels {
            width: dst_w,
            height: dst_h,
            rgba,
        })
    }
}
