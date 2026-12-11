//! Linux 上运行期通过 `dlopen` 动态加载系统 `GStreamer`（`libgstreamer-1.0`、`libgstapp-1.0`、
//! `libgobject-2.0`、`libglib-2.0`）播放音视频并从 `appsink` 拉取 RGBA 帧。
//!
//! 系统未安装 `GStreamer` 或缺少解码插件时不会崩溃，而是返回给用户看的清晰原因。

#![allow(unsafe_code)] // `dlopen` / `dlsym` 动态符号解析及 GStreamer C ABI 调用

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{MediaInfo, MediaKind, Pixels, PlaybackSnapshot, fit_size};

const GST_STATE_NULL: c_int = 1;
const GST_STATE_PAUSED: c_int = 3;
const GST_STATE_PLAYING: c_int = 4;
const GST_STATE_CHANGE_FAILURE: c_int = 0;
const GST_FORMAT_TIME: c_int = 3;
const GST_SEEK_FLAG_FLUSH: c_uint = 1;
const GST_SEEK_FLAG_ACCURATE: c_uint = 2;
const GST_MAP_READ: c_uint = 1;
const GST_MESSAGE_EOS: c_uint = 1 << 0;
const GST_MESSAGE_ERROR: c_uint = 1 << 1;
const GST_SECOND: u64 = 1_000_000_000;
const PREROLL_TIMEOUT_NS: u64 = 8 * GST_SECOND;

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

#[repr(C)]
struct GstMapInfo {
    memory: *mut c_void,
    flags: c_uint,
    data: *mut u8,
    size: usize,
    maxsize: usize,
    user_data: [*mut c_void; 4],
    _gst_reserved: [*mut c_void; 4],
}

#[derive(Clone, Copy)]
struct GstApi {
    gst_init_check:
        unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char, *mut *mut GError) -> c_int,
    gst_element_factory_make: unsafe extern "C" fn(*const c_char, *const c_char) -> *mut c_void,
    gst_parse_bin_from_description:
        unsafe extern "C" fn(*const c_char, c_int, *mut *mut GError) -> *mut c_void,
    gst_element_set_state: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    gst_element_get_state: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int, u64) -> c_int,
    gst_element_query_duration: unsafe extern "C" fn(*mut c_void, c_int, *mut i64) -> c_int,
    gst_element_query_position: unsafe extern "C" fn(*mut c_void, c_int, *mut i64) -> c_int,
    gst_element_seek:
        unsafe extern "C" fn(*mut c_void, f64, c_int, c_uint, c_int, i64, c_int, i64) -> c_int,
    gst_element_get_bus: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    gst_bus_pop_filtered: unsafe extern "C" fn(*mut c_void, c_uint) -> *mut c_void,
    gst_message_parse_error: unsafe extern "C" fn(*mut c_void, *mut *mut GError, *mut *mut c_char),
    gst_mini_object_unref: unsafe extern "C" fn(*mut c_void),
    gst_object_unref: unsafe extern "C" fn(*mut c_void),
    gst_bin_get_by_name: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    gst_sample_get_buffer: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    gst_sample_get_caps: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    gst_caps_get_structure: unsafe extern "C" fn(*mut c_void, c_uint) -> *mut c_void,
    gst_structure_get_int: unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_int) -> c_int,
    gst_buffer_map: unsafe extern "C" fn(*mut c_void, *mut GstMapInfo, c_uint) -> c_int,
    gst_buffer_unmap: unsafe extern "C" fn(*mut c_void, *mut GstMapInfo),
    gst_app_sink_try_pull_preroll: unsafe extern "C" fn(*mut c_void, u64) -> *mut c_void,
    gst_app_sink_try_pull_sample: unsafe extern "C" fn(*mut c_void, u64) -> *mut c_void,
    g_object_set: unsafe extern "C" fn(*mut c_void, *const c_char, ...),
    g_filename_to_uri:
        unsafe extern "C" fn(*const c_char, *const c_char, *mut *mut GError) -> *mut c_char,
    g_free: unsafe extern "C" fn(*mut c_void),
    g_error_free: unsafe extern "C" fn(*mut GError),
}

// SAFETY: 加载后的 GStreamer 函数指针和动态库句柄为进程全局只读常量。
unsafe impl Send for GstApi {}
// SAFETY: 同上。
unsafe impl Sync for GstApi {}

static GST: OnceLock<Result<GstApi, String>> = OnceLock::new();

fn api() -> Result<&'static GstApi, String> {
    GST.get_or_init(load_gst).as_ref().map_err(Clone::clone)
}

unsafe fn open_lib(names: &[&CStr]) -> Option<*mut c_void> {
    for name in names {
        // SAFETY: `name` 为 NUL 结尾常量，以 `RTLD_LAZY | RTLD_LOCAL` 打开共享库。
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if !handle.is_null() {
            return Some(handle);
        }
    }
    None
}

unsafe fn sym<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
    // SAFETY: `handle` 为 `dlopen` 返回的有效库句柄，`name` 为 NUL 结尾符号名，调用方保证 `T`
    // 与目标 C 函数签名完全一致。
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: POSIX 保证函数指针可与 `*mut c_void` 互转。
    Some(unsafe { std::mem::transmute_copy(&ptr) })
}

fn load_gst() -> Result<GstApi, String> {
    let missing = || inlay_i18n::t!("preview-media-gstreamer-missing").to_owned();
    // SAFETY: 按标准 soname 尝试加载系统 GStreamer、gst-app、GObject 和 GLib 动态库。
    unsafe {
        let gst =
            open_lib(&[c"libgstreamer-1.0.so.0", c"libgstreamer-1.0.so"]).ok_or_else(missing)?;
        let app = open_lib(&[c"libgstapp-1.0.so.0", c"libgstapp-1.0.so"]).ok_or_else(missing)?;
        let gobj = open_lib(&[c"libgobject-2.0.so.0", c"libgobject-2.0.so"]).ok_or_else(missing)?;
        let glib = open_lib(&[c"libglib-2.0.so.0", c"libglib-2.0.so"]).ok_or_else(missing)?;

        let api = GstApi {
            gst_init_check: sym(gst, c"gst_init_check").ok_or_else(missing)?,
            gst_element_factory_make: sym(gst, c"gst_element_factory_make").ok_or_else(missing)?,
            gst_parse_bin_from_description: sym(gst, c"gst_parse_bin_from_description")
                .ok_or_else(missing)?,
            gst_element_set_state: sym(gst, c"gst_element_set_state").ok_or_else(missing)?,
            gst_element_get_state: sym(gst, c"gst_element_get_state").ok_or_else(missing)?,
            gst_element_query_duration: sym(gst, c"gst_element_query_duration")
                .ok_or_else(missing)?,
            gst_element_query_position: sym(gst, c"gst_element_query_position")
                .ok_or_else(missing)?,
            gst_element_seek: sym(gst, c"gst_element_seek").ok_or_else(missing)?,
            gst_element_get_bus: sym(gst, c"gst_element_get_bus").ok_or_else(missing)?,
            gst_bus_pop_filtered: sym(gst, c"gst_bus_pop_filtered").ok_or_else(missing)?,
            gst_message_parse_error: sym(gst, c"gst_message_parse_error").ok_or_else(missing)?,
            gst_mini_object_unref: sym(gst, c"gst_mini_object_unref").ok_or_else(missing)?,
            gst_object_unref: sym(gst, c"gst_object_unref").ok_or_else(missing)?,
            gst_bin_get_by_name: sym(gst, c"gst_bin_get_by_name").ok_or_else(missing)?,
            gst_sample_get_buffer: sym(gst, c"gst_sample_get_buffer").ok_or_else(missing)?,
            gst_sample_get_caps: sym(gst, c"gst_sample_get_caps").ok_or_else(missing)?,
            gst_caps_get_structure: sym(gst, c"gst_caps_get_structure").ok_or_else(missing)?,
            gst_structure_get_int: sym(gst, c"gst_structure_get_int").ok_or_else(missing)?,
            gst_buffer_map: sym(gst, c"gst_buffer_map").ok_or_else(missing)?,
            gst_buffer_unmap: sym(gst, c"gst_buffer_unmap").ok_or_else(missing)?,
            gst_app_sink_try_pull_preroll: sym(app, c"gst_app_sink_try_pull_preroll")
                .ok_or_else(missing)?,
            gst_app_sink_try_pull_sample: sym(app, c"gst_app_sink_try_pull_sample")
                .ok_or_else(missing)?,
            g_object_set: sym(gobj, c"g_object_set").ok_or_else(missing)?,
            g_filename_to_uri: sym(glib, c"g_filename_to_uri").ok_or_else(missing)?,
            g_free: sym(glib, c"g_free").ok_or_else(missing)?,
            g_error_free: sym(glib, c"g_error_free").ok_or_else(missing)?,
        };

        let mut err: *mut GError = std::ptr::null_mut();
        let ok = (api.gst_init_check)(std::ptr::null_mut(), std::ptr::null_mut(), &mut err);
        if !err.is_null() {
            (api.g_error_free)(err);
        }
        if ok == 0 {
            return Err(missing());
        }
        Ok(api)
    }
}

pub(super) fn supported() -> bool {
    api().is_ok()
}

pub(super) fn first_frame(
    path: &Path,
    max_width: u32,
    max_height: u32,
) -> Result<(MediaInfo, Option<Pixels>), String> {
    let (_, info, frame) = Player::open(path, 0.0, true, 1.0, false)?;
    let frame = frame.map(|px| {
        let (w, h) = fit_size(px.width, px.height, max_width, max_height);
        if (w, h) == (px.width, px.height) {
            px
        } else {
            crate::image::resize(&px, w, h)
        }
    });
    Ok((info, frame))
}

pub(super) struct Player {
    gst: &'static GstApi,
    playbin: *mut c_void,
    appsink: *mut c_void,
    bus: *mut c_void,
    info: MediaInfo,
    playing: bool,
    ended: bool,
    rate: f32,
    looping: bool,
    seek_hold: Option<(f64, Instant)>,
}

impl Player {
    pub(super) fn open(
        path: &Path,
        volume: f32,
        muted: bool,
        rate: f32,
        looping: bool,
    ) -> Result<(Player, MediaInfo, Option<Pixels>), String> {
        let gst = api()?;
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| inlay_i18n::t!("preview-media-unsupported").to_owned())?;

        // SAFETY: 所有指针均通过已加载的 GStreamer/GLib API 创建并在出错时及时释放。
        unsafe {
            let mut err: *mut GError = std::ptr::null_mut();
            let uri = (gst.g_filename_to_uri)(c_path.as_ptr(), std::ptr::null(), &mut err);
            if uri.is_null() {
                let msg = take_gerror(gst, err);
                return Err(open_failed(&msg));
            }
            let playbin = (gst.gst_element_factory_make)(c"playbin".as_ptr(), c"player".as_ptr());
            if playbin.is_null() {
                (gst.g_free)(uri.cast());
                return Err(inlay_i18n::t!("preview-media-gstreamer-missing").to_owned());
            }

            let bin_desc = c"videoconvert ! videoscale ! video/x-raw,format=RGBA ! appsink name=sink sync=true drop=true max-buffers=1";
            let mut bin_err: *mut GError = std::ptr::null_mut();
            let video_bin =
                (gst.gst_parse_bin_from_description)(bin_desc.as_ptr(), 1, &mut bin_err);
            if !bin_err.is_null() {
                let _ = take_gerror(gst, bin_err);
            }
            let appsink = if !video_bin.is_null() {
                let sink = (gst.gst_bin_get_by_name)(video_bin, c"sink".as_ptr());
                (gst.g_object_set)(
                    playbin,
                    c"video-sink".as_ptr(),
                    video_bin,
                    std::ptr::null_mut::<c_void>(),
                );
                sink
            } else {
                std::ptr::null_mut()
            };

            (gst.g_object_set)(
                playbin,
                c"uri".as_ptr(),
                uri,
                std::ptr::null_mut::<c_void>(),
            );
            (gst.g_free)(uri.cast());
            (gst.g_object_set)(
                playbin,
                c"volume".as_ptr(),
                f64::from(volume),
                std::ptr::null_mut::<c_void>(),
            );
            (gst.g_object_set)(
                playbin,
                c"mute".as_ptr(),
                c_int::from(muted),
                std::ptr::null_mut::<c_void>(),
            );

            let bus = (gst.gst_element_get_bus)(playbin);
            let mut player = Player {
                gst,
                playbin,
                appsink,
                bus,
                info: MediaInfo {
                    kind: super::kind_of(path).unwrap_or(MediaKind::Video),
                    duration_secs: 0.0,
                    width: 0,
                    height: 0,
                    has_video: false,
                    has_audio: false,
                },
                playing: false,
                ended: false,
                rate,
                looping,
                seek_hold: None,
            };

            let state_rc = (gst.gst_element_set_state)(playbin, GST_STATE_PAUSED);
            if state_rc == GST_STATE_CHANGE_FAILURE {
                return Err(drain_bus_error(gst, bus)
                    .unwrap_or_else(|| inlay_i18n::t!("preview-media-unsupported").to_owned()));
            }
            let mut cur_state = 0;
            let mut pending = 0;
            let wait_rc = (gst.gst_element_get_state)(
                playbin,
                &mut cur_state,
                &mut pending,
                PREROLL_TIMEOUT_NS,
            );
            if wait_rc == GST_STATE_CHANGE_FAILURE {
                return Err(drain_bus_error(gst, bus)
                    .unwrap_or_else(|| inlay_i18n::t!("preview-media-unsupported").to_owned()));
            }
            if let Some(err_msg) = drain_bus_error(gst, bus) {
                return Err(err_msg);
            }

            let mut dur_ns: i64 = 0;
            let duration_secs =
                if (gst.gst_element_query_duration)(playbin, GST_FORMAT_TIME, &mut dur_ns) != 0
                    && dur_ns > 0
                {
                    dur_ns as f64 / GST_SECOND as f64
                } else {
                    0.0
                };

            let first = if !appsink.is_null() {
                let sample = (gst.gst_app_sink_try_pull_preroll)(appsink, 200_000_000);
                sample_to_pixels(gst, sample, super::MAX_FRAME_SIDE, super::MAX_FRAME_SIDE)
            } else {
                None
            };

            let (width, height, has_video) = match &first {
                Some(px) => (px.width, px.height, true),
                None => (0, 0, false),
            };
            let kind = if has_video {
                MediaKind::Video
            } else {
                super::kind_of(path).unwrap_or(MediaKind::Audio)
            };
            let info = MediaInfo {
                kind,
                duration_secs,
                width,
                height,
                has_video,
                has_audio: !has_video || super::kind_of(path) == Some(MediaKind::Video),
            };
            player.info = info;

            Ok((player, info, first))
        }
    }

    pub(super) fn play(&mut self) {
        // SAFETY: `playbin` 有效，查询当前时间。
        let raw_pos = unsafe { self.query_pos_ns() as f64 / GST_SECOND as f64 };
        let pos = self
            .seek_hold
            .filter(|&(_, until)| Instant::now() < until)
            .map_or(raw_pos, |(target, _)| target);
        let rewound = self.ended
            || (self.info.duration_secs > 0.0 && pos >= (self.info.duration_secs - 0.05).max(0.0));
        if rewound {
            self.seek(0.0);
        }
        self.playing = true;
        self.ended = false;
        // SAFETY: `playbin` 有效。
        unsafe {
            (self.gst.gst_element_set_state)(self.playbin, GST_STATE_PLAYING);
            if !rewound && (self.rate - 1.0).abs() > f32::EPSILON {
                let pos = self.query_pos_ns();
                (self.gst.gst_element_seek)(
                    self.playbin,
                    f64::from(self.rate),
                    GST_FORMAT_TIME,
                    GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                    1, // GST_SEEK_TYPE_SET
                    pos,
                    0, // GST_SEEK_TYPE_NONE
                    -1,
                );
            }
        }
    }

    pub(super) fn pause(&mut self) {
        self.playing = false;
        // SAFETY: `playbin` 有效。
        unsafe {
            (self.gst.gst_element_set_state)(self.playbin, GST_STATE_PAUSED);
        }
    }

    pub(super) fn seek(&mut self, secs: f64) {
        let clamped = if self.info.duration_secs > 0.0 {
            secs.clamp(0.0, self.info.duration_secs)
        } else {
            secs.max(0.0)
        };
        let ns = (clamped * GST_SECOND as f64).round() as i64;
        self.ended = false;
        self.seek_hold = Some((clamped, Instant::now() + Duration::from_millis(600)));
        // SAFETY: `playbin` 有效，使用精确刷新 seek。
        unsafe {
            (self.gst.gst_element_seek)(
                self.playbin,
                f64::from(self.rate),
                GST_FORMAT_TIME,
                GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                1,
                ns,
                0,
                -1,
            );
        }
    }

    pub(super) fn set_volume(&mut self, volume: f32) {
        // SAFETY: `playbin` 有效，`g_object_set` 按可变参数规则以 `NULL` 结束。
        unsafe {
            (self.gst.g_object_set)(
                self.playbin,
                c"volume".as_ptr(),
                f64::from(volume),
                std::ptr::null_mut::<c_void>(),
            );
        }
    }

    pub(super) fn set_muted(&mut self, muted: bool) {
        // SAFETY: `playbin` 有效，`g_object_set` 按可变参数规则以 `NULL` 结束。
        unsafe {
            (self.gst.g_object_set)(
                self.playbin,
                c"mute".as_ptr(),
                c_int::from(muted),
                std::ptr::null_mut::<c_void>(),
            );
        }
    }

    pub(super) fn set_rate(&mut self, rate: f32) {
        self.rate = rate;
        if self.playing {
            // SAFETY: 播放状态下从当前位置按新倍速执行 flush seek 即可切换倍速。
            unsafe {
                let pos = self.query_pos_ns();
                (self.gst.gst_element_seek)(
                    self.playbin,
                    f64::from(rate),
                    GST_FORMAT_TIME,
                    GST_SEEK_FLAG_FLUSH | GST_SEEK_FLAG_ACCURATE,
                    1,
                    pos,
                    0,
                    -1,
                );
            }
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
        // SAFETY: 分别读取总线上的错误和 EOS 消息、查询当前时间并从 `appsink` 拉取视频帧。
        unsafe {
            if !self.bus.is_null() {
                while !{
                    let msg = (self.gst.gst_bus_pop_filtered)(self.bus, GST_MESSAGE_ERROR);
                    if msg.is_null() {
                        true
                    } else {
                        let mut err: *mut GError = std::ptr::null_mut();
                        let mut debug: *mut c_char = std::ptr::null_mut();
                        (self.gst.gst_message_parse_error)(msg, &mut err, &mut debug);
                        if !debug.is_null() {
                            (self.gst.g_free)(debug.cast());
                        }
                        if !err.is_null() {
                            (self.gst.g_error_free)(err);
                        }
                        (self.gst.gst_mini_object_unref)(msg);
                        self.playing = false;
                        false
                    }
                } {}

                loop {
                    let msg = (self.gst.gst_bus_pop_filtered)(self.bus, GST_MESSAGE_EOS);
                    if msg.is_null() {
                        break;
                    }
                    (self.gst.gst_mini_object_unref)(msg);
                    if self.looping {
                        self.seek(0.0);
                        (self.gst.gst_element_set_state)(self.playbin, GST_STATE_PLAYING);
                    } else {
                        self.playing = false;
                        self.ended = true;
                        (self.gst.gst_element_set_state)(self.playbin, GST_STATE_PAUSED);
                    }
                }
            }

            let raw_pos = self.query_pos_ns() as f64 / GST_SECOND as f64;
            let pos_secs = if let Some((target, until)) = self.seek_hold {
                if (raw_pos - target).abs() <= 0.25 || Instant::now() >= until {
                    self.seek_hold = None;
                    raw_pos
                } else {
                    target
                }
            } else {
                raw_pos
            };
            let frame = if !self.appsink.is_null() {
                let mut sample = (self.gst.gst_app_sink_try_pull_sample)(self.appsink, 0);
                if sample.is_null() && !self.playing {
                    sample = (self.gst.gst_app_sink_try_pull_preroll)(self.appsink, 0);
                }
                sample_to_pixels(self.gst, sample, max_width, max_height)
            } else {
                None
            };

            (
                PlaybackSnapshot {
                    playing: self.playing,
                    ended: self.ended,
                    position_secs: pos_secs,
                    duration_secs: self.info.duration_secs,
                },
                frame,
            )
        }
    }

    unsafe fn query_pos_ns(&self) -> i64 {
        let mut pos: i64 = 0;
        // SAFETY: `playbin` 有效。
        if unsafe { (self.gst.gst_element_query_position)(self.playbin, GST_FORMAT_TIME, &mut pos) }
            != 0
            && pos >= 0
        {
            pos
        } else {
            0
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: 按序停止管线并归还引用计数。
        unsafe {
            (self.gst.gst_element_set_state)(self.playbin, GST_STATE_NULL);
            if !self.bus.is_null() {
                (self.gst.gst_object_unref)(self.bus);
            }
            if !self.appsink.is_null() {
                (self.gst.gst_object_unref)(self.appsink);
            }
            (self.gst.gst_object_unref)(self.playbin);
        }
    }
}

fn open_failed(detail: &str) -> String {
    inlay_i18n::t!("preview-media-open-failed", error = detail).to_owned()
}

unsafe fn take_gerror(gst: &GstApi, err: *mut GError) -> String {
    if err.is_null() {
        return inlay_i18n::t!("preview-media-unsupported").to_owned();
    }
    // SAFETY: `err` 为有效的 `GError`。
    let text = unsafe {
        if (*err).message.is_null() {
            inlay_i18n::t!("preview-media-unsupported").to_owned()
        } else {
            CStr::from_ptr((*err).message)
                .to_string_lossy()
                .into_owned()
        }
    };
    // SAFETY: 释放由 GLib 分配的 `GError`。
    unsafe { (gst.g_error_free)(err) };
    text
}

unsafe fn drain_bus_error(gst: &GstApi, bus: *mut c_void) -> Option<String> {
    if bus.is_null() {
        return None;
    }
    // SAFETY: 读取总线上的错误消息。
    unsafe {
        let msg = (gst.gst_bus_pop_filtered)(bus, GST_MESSAGE_ERROR);
        if msg.is_null() {
            return None;
        }
        let mut err: *mut GError = std::ptr::null_mut();
        let mut debug: *mut c_char = std::ptr::null_mut();
        (gst.gst_message_parse_error)(msg, &mut err, &mut debug);
        if !debug.is_null() {
            (gst.g_free)(debug.cast());
        }
        let text = take_gerror(gst, err);
        (gst.gst_mini_object_unref)(msg);
        Some(open_failed(&text))
    }
}

unsafe fn sample_to_pixels(
    gst: &GstApi,
    sample: *mut c_void,
    max_width: u32,
    max_height: u32,
) -> Option<Pixels> {
    if sample.is_null() {
        return None;
    }
    // SAFETY: `sample` 为 `GstSample`，用完调用 `gst_mini_object_unref` 释放。
    unsafe {
        let caps = (gst.gst_sample_get_caps)(sample);
        let buffer = (gst.gst_sample_get_buffer)(sample);
        let mut out = None;
        if !caps.is_null() && !buffer.is_null() {
            let st = (gst.gst_caps_get_structure)(caps, 0);
            let mut w: c_int = 0;
            let mut h: c_int = 0;
            if !st.is_null()
                && (gst.gst_structure_get_int)(st, c"width".as_ptr(), &mut w) != 0
                && (gst.gst_structure_get_int)(st, c"height".as_ptr(), &mut h) != 0
                && w > 0
                && h > 0
            {
                let mut map = std::mem::zeroed::<GstMapInfo>();
                if (gst.gst_buffer_map)(buffer, &mut map, GST_MAP_READ) != 0 {
                    let (w_u, h_u) = (w as u32, h as u32);
                    let row_bytes = w_u as usize * 4;
                    let stride = map.size / h_u as usize;
                    if !map.data.is_null() && stride >= row_bytes {
                        let data = std::slice::from_raw_parts(map.data, map.size);
                        let mut rgba = Vec::with_capacity(row_bytes * h_u as usize);
                        for y in 0..h_u as usize {
                            let row = &data[y * stride..y * stride + row_bytes];
                            rgba.extend_from_slice(row);
                        }
                        let raw = Pixels {
                            width: w_u,
                            height: h_u,
                            rgba,
                        };
                        let (dw, dh) = fit_size(w_u, h_u, max_width, max_height);
                        out = Some(if (dw, dh) == (w_u, h_u) {
                            raw
                        } else {
                            crate::image::resize(&raw, dw, dh)
                        });
                    }
                    (gst.gst_buffer_unmap)(buffer, &mut map);
                }
            }
        }
        (gst.gst_mini_object_unref)(sample);
        out
    }
}
