//! `.http` 请求文件的测试：行号栏中发送请求的按钮，以及发送后显示响应的标签页。

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

use super::*;
use crate::app::editor::http::RunMark;
use crate::keymap::Action;
use crate::layout::Setting;

fn curl_available() -> bool {
    crate::web::command("curl")
        .arg("--version")
        .output()
        .is_ok()
}

/// 在本机启动只应答一次的服务端，返回端口和取回请求行的线程。
fn serve_once() -> (u16, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
        }
        let reply = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: 12\r\nConnection: close\r\n\r\n{\"ok\": true}";
        (&stream).write_all(reply.as_bytes()).unwrap();
        first.trim().to_owned()
    });
    (port, server)
}

/// 请求行的行号栏中有发送按钮；点击后在后台发送，响应显示在只读的「响应」标签页中，按 HTTP
/// 着色。不是 `.http` 文件时命令不可用。没有 `curl` 时跳过。
#[test]
fn the_gutter_button_sends_the_request_and_shows_the_response() {
    if !curl_available() {
        return;
    }
    let (port, server) = serve_once();
    let dir = sample_folder("http-send");
    let file = dir.join("api.http");
    let text = format!("@host = http://127.0.0.1:{port}\n\n### 列出\nGET {{{{host}}}}/items\n");
    std::fs::write(&file, text).unwrap();
    let mut app = app_with(&file, false);
    assert!(app.action_available(Action::SendHttpRequest));
    paint(&mut app);

    let hit = *app.hits.http_runs.first().expect("请求行有发送按钮");
    let button = hit.rect;
    assert_eq!(hit.target.line, 3);
    let (x, y) = (button.x + button.w / 2.0, button.y + button.h / 2.0);
    app.on_mouse_move(x, y);
    assert_eq!(app.hover_at(x, y), Hover::HttpRun(hit.target));
    app.overlays.tooltip.warm_active = true;
    paint(&mut app);
    assert_eq!(
        app.overlays.tooltip.last.borrow().as_ref().unwrap().1,
        "发送请求"
    );
    app.on_mouse_down(MouseButton::Left);
    // 发送期间按钮转动，悬停提示改为取消。
    let id = app.editor.active().unwrap().id;
    assert_eq!(app.http_mark(id), Some((3, RunMark::Running)));
    assert!(app.http_sending(3));
    assert_eq!(app.status_text().as_deref(), Some("正在发送请求…"));

    // 测试中没有事件循环：反复取结果，直到响应标签页出现。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.http_busy() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
        app.poll_http();
    }
    assert_eq!(server.join().unwrap(), "GET /items HTTP/1.1");
    let doc = app.editor.active().unwrap();
    let title = format!("响应：GET http://127.0.0.1:{port}/items");
    assert_eq!(doc.title.as_deref(), Some(title.as_str()));
    assert_eq!(doc.highlighter.language().id, "http");
    let shown = doc.text().rope().unwrap().to_string();
    assert!(shown.starts_with("HTTP/1.1 200 OK\n"), "{shown}");
    assert!(shown.ends_with("\n\n{\"ok\": true}"), "{shown}");

    // 响应标签页不是 `.http` 文件，发送请求的命令不可用，按键留给其他命令。
    assert!(!app.action_available(Action::SendHttpRequest));
    assert!(!app.send_http_request(None));
    let _ = std::fs::remove_dir_all(&dir);
}

/// 再点一次正在发送的请求即取消：结束 `curl`，不显示响应。没有 `curl` 时跳过。
#[test]
fn clicking_a_sending_request_again_cancels_it() {
    if !curl_available() {
        return;
    }
    // 只接受连接、不应答的服务端：请求一直停在等待响应。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = sample_folder("http-cancel");
    let file = dir.join("api.http");
    std::fs::write(&file, format!("GET http://127.0.0.1:{port}/slow\n")).unwrap();
    let mut app = app_with(&file, false);
    let tabs = app.editor.tab_count();

    assert!(app.send_http_request(Some(0)));
    assert!(app.http_sending(0));
    let _held = listener.accept().unwrap();
    paint(&mut app);
    let before = app.hits.http_runs[0];
    assert!(app.run_action(Action::ToggleBookmark));
    paint(&mut app);
    assert!(app.editor.active().unwrap().bookmarks().contains(0));
    let hit = app.hits.http_runs[0];
    assert_eq!(hit, before);
    let button = hit.rect;
    let (x, y) = (button.x + button.w / 2.0, button.y + button.h / 2.0);
    app.on_mouse_move(x, y);
    for (animations, name) in [
        (true, "http-bookmark-and-cancel"),
        (false, "http-bookmark-and-cancel-reduced-motion"),
    ] {
        app.config.ui_animations = Some(animations);
        app.overlays.tooltip.warm_active = true;
        shoot_if_asked(&mut app, name);
        #[cfg(unix)]
        assert!(near(pixel(&app, (x, y)), app.palette.git_added));
        assert!(
            app.overlays
                .tooltip
                .last
                .borrow()
                .as_ref()
                .is_some_and(|(_, label, _)| label.contains("取消请求"))
        );
    }
    assert_eq!(app.hover_at(x, y), Hover::HttpRun(hit.target));
    app.on_mouse_down(MouseButton::Left);
    assert!(!app.http_sending(0));
    assert_eq!(app.status.message.as_deref(), Some("已取消请求"));
    std::thread::sleep(std::time::Duration::from_millis(100));
    app.poll_http();
    assert_eq!(app.editor.tab_count(), tabs);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_stop_follows_the_request_after_editing_and_undo() {
    if !curl_available() {
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = sample_folder("http-stop-follows-edit");
    let file = dir.join("api.http");
    std::fs::write(&file, format!("  GET http://127.0.0.1:{port}/slow\n")).unwrap();
    let mut app = app_with(&file, false);
    let id = app.editor.active().unwrap().id;
    assert!(app.send_http_request(Some(0)));
    let _held = listener.accept().unwrap();
    paint(&mut app);
    let old = app.hits.http_runs[0].rect;

    app.jump_to(0, 0, 0);
    app.run(Command::Insert("# note\n".to_owned()));
    assert!(
        app.http_run_at(old.x + old.w / 2.0, old.y + old.h / 2.0)
            .is_none()
    );
    assert_eq!(app.http_mark(id), Some((1, RunMark::Running)));
    app.run(Command::Undo);
    assert_eq!(app.http_mark(id), Some((0, RunMark::Running)));
    app.run(Command::Redo);
    paint(&mut app);
    let hit = app.hits.http_runs[0];
    assert!(hit.running);
    assert_eq!(hit.target.line, 1);
    let at = (hit.rect.x + hit.rect.w / 2.0, hit.rect.y + hit.rect.h / 2.0);
    app.on_mouse_move(at.0, at.1);
    app.overlays.tooltip.warm_active = true;
    shoot_if_asked(&mut app, "http-stop-follows-edit");
    assert!(
        app.overlays
            .tooltip
            .last
            .borrow()
            .as_ref()
            .unwrap()
            .1
            .contains("取消请求")
    );
    click(&mut app, at);
    assert!(!app.http_busy(), "点击后应结束旧请求，不能发起新请求");
    assert_eq!(app.status.message.as_deref(), Some("已取消请求"));

    // 整行替换之后，新请求不能继承旧请求的停止图标；状态栏仍能明确取消旧请求。
    assert!(app.send_http_request(Some(1)));
    let _replacement_held = listener.accept().unwrap();
    let doc = app.editor.active_mut().unwrap();
    doc.selection = Selection::new(doc.text().line_start(1), doc.text().end_pos());
    app.run(Command::Insert(format!(
        "GET http://127.0.0.1:{port}/new\n"
    )));
    paint(&mut app);
    assert!(app.http_busy());
    assert!(app.http_mark(id).is_none());
    assert!(!app.hits.http_runs[0].running);
    let (stop, _) = app
        .hits
        .status
        .iter()
        .copied()
        .find(|(_, item)| *item == StatusItem::HttpCancel)
        .unwrap();
    let at = (stop.x + stop.w / 2.0, stop.y + stop.h / 2.0);
    app.on_mouse_move(at.0, at.1);
    app.overlays.tooltip.warm_active = true;
    shoot_if_asked(&mut app, "http-stop-after-request-replaced");
    assert_eq!(
        app.overlays.tooltip.last.borrow().as_ref().unwrap().1,
        "取消请求"
    );
    click(&mut app, at);
    assert!(!app.http_busy());
    let _ = std::fs::remove_dir_all(&dir);
}

fn accept_request(listener: &TcpListener, path: &str) -> BufReader<TcpStream> {
    use std::io::ErrorKind::WouldBlock;
    use std::time::{Duration, Instant};

    listener.set_nonblocking(true).unwrap();
    let started = Instant::now();
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error)
                if error.kind() == WouldBlock && started.elapsed() < Duration::from_secs(5) =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("未收到 {path} 请求：{error}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    assert_eq!(first.trim(), format!("GET {path} HTTP/1.1"));
    reader
}

#[test]
fn http_joined_request_does_not_inherit_the_old_stop_button() {
    if !curl_available() {
        return;
    }
    use_vscode_keys();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = sample_folder("http-join");
    let file = dir.join("api.http");
    let first = format!("GET http://127.0.0.1:{port}/other");
    std::fs::write(
        &file,
        format!("{first}\n###\nGET http://127.0.0.1:{port}/slow\n"),
    )
    .unwrap();
    let mut app = app_with(&file, false);
    assert!(app.send_http_request(Some(2)));
    let original = accept_request(&listener, "/slow");
    app.jump_to(2, 0, 0);
    paint(&mut app);
    let other = app
        .hits
        .http_runs
        .iter()
        .find(|hit| hit.target.line == 0)
        .unwrap()
        .rect;
    app.on_mouse_move(other.x + other.w / 2.0, other.y + other.h / 2.0);
    // 点击会替换当前请求。发送快捷键作用于光标处，会取消 /slow 而不发送 /other。
    app.overlays.tooltip.warm_active = true;
    paint(&mut app);
    assert_eq!(
        app.overlays.tooltip.last.borrow().as_ref().unwrap().1,
        "发送请求并停止正在发送的请求"
    );
    assert!(app.http_send_at_caret_cancels());
    assert!(super::navigation::press(
        &mut app,
        &["alt", "cmd"],
        crate::keymap::KeyCode::Char('r'),
    ));
    assert!(!app.http_busy());
    drop(original);
    assert!(app.send_http_request(Some(2)));
    let _old = accept_request(&listener, "/slow");

    let doc = app.editor.active_mut().unwrap();
    doc.selection = Selection::new(first.len(), doc.text().line_start(2));
    app.run(Command::Insert(" ".to_owned()));
    paint(&mut app);
    assert!(app.http_busy());
    let [button] = app.hits.http_runs.as_slice() else {
        panic!("合并后应只有一个请求按钮");
    };
    assert_eq!(button.target.line, 0);
    assert!(!button.running);
    let at = (
        button.rect.x + button.rect.w / 2.0,
        button.rect.y + button.rect.h / 2.0,
    );
    app.on_mouse_move(at.0, at.1);
    app.overlays.tooltip.warm_active = true;
    shoot_icon_state_if_asked(&mut app, "http-joined-request-stays-send");
    assert!(
        app.overlays
            .tooltip
            .last
            .borrow()
            .as_ref()
            .unwrap()
            .1
            .contains("发送请求并停止正在发送的请求")
    );
    click(&mut app, at);
    let _new = accept_request(&listener, "/other");
    assert!(app.http_sending(0));
    assert!(app.run_action(Action::CancelHttpRequest));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_changed_payload_detaches_stop_until_undo() {
    if !curl_available() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = sample_folder("http-edit-payload");
    let file = dir.join("api.http");
    let text = format!(
        "@route = slow\n\n###\nGET http://127.0.0.1:{port}/{{{{route}}}}\nX-Test: original\n"
    );
    std::fs::write(&file, &text).unwrap();
    let mut app = app_with(&file, false);
    assert!(app.send_http_request(Some(3)));
    let _held = accept_request(&listener, "/slow");
    app.jump_to(4, 0, 0);
    assert!(app.http_send_at_caret_cancels());

    // 变量值和请求头都属于已发送的数据，即使起点没有挪动也会改变请求身份。
    for (original, replacement) in [("slow", "other"), ("original", "edited")] {
        let start = text.find(original).unwrap();
        app.editor.active_mut().unwrap().selection = Selection::new(start, start + original.len());
        app.run(Command::Insert(replacement.to_owned()));
        paint(&mut app);
        assert!(app.http_busy());
        assert!(!app.hits.http_runs[0].running);
        app.run(Command::Undo);
        paint(&mut app);
        assert!(app.hits.http_runs[0].running);
    }

    app.jump_to(4, 0, 0);
    assert!(app.http_send_at_caret_cancels());
    assert!(app.run_action(Action::SendHttpRequest));
    assert!(!app.http_busy());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_cancel_command_works_without_the_gutter_or_status_bar() {
    if !curl_available() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = sample_folder("http-command-cancel");
    let file = dir.join("api.http");
    std::fs::write(&file, format!("GET http://127.0.0.1:{port}/slow\n")).unwrap();
    let mut app = app_with(&file, false);
    assert!(!app.action_available(Action::CancelHttpRequest));
    app.settings_toggle(Setting::StatusBar);
    assert!(app.send_http_request(Some(0)));
    let _held = accept_request(&listener, "/slow");

    let doc = app.editor.active_mut().unwrap();
    doc.selection = Selection::new(0, doc.text().end_pos());
    app.run(Command::Insert("# 请求已移除\n".to_owned()));
    app.settings_toggle(Setting::LineNumbers);
    paint(&mut app);
    assert!(!app.status_bar_shown());
    assert!(!app.line_numbers_shown());
    assert!(app.hits.http_runs.is_empty());
    assert!(
        !app.hits
            .status
            .iter()
            .any(|(_, item)| *item == StatusItem::HttpCancel)
    );
    assert!(app.run_action(Action::NewFile));
    assert!(!app.action_available(Action::SendHttpRequest));
    assert!(app.action_available(Action::CancelHttpRequest));

    assert!(app.run_action(Action::ShowCommands));
    app.edit_field(|field| field.insert("取消 HTTP"));
    assert_eq!(
        crate::app::palette()[app.overlays.picker.hits[0]],
        Action::CancelHttpRequest
    );
    shoot_icon_state_if_asked(&mut app, "http-cancel-from-command-palette");
    app.picker_accept();
    assert!(!app.http_busy());
    assert!(
        app.notices
            .cards()
            .iter()
            .any(|notice| notice.text == "已取消请求")
    );
    assert!(!app.action_available(Action::CancelHttpRequest));
    app.open_palette();
    app.edit_field(|field| field.insert("Cancel HTTP Request"));
    assert!(app.overlays.picker.hits.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_buttons_distinguish_the_two_panes_even_for_the_same_request() {
    if !curl_available() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let dir = sample_folder("http-split");
    let first = dir.join("api.http");
    let other = dir.join("other.http");
    std::fs::write(&first, format!("GET http://127.0.0.1:{port}/slow\n")).unwrap();
    std::fs::write(&other, format!("GET http://127.0.0.1:{port}/other\n")).unwrap();
    let mut app = app_with(&first, false);
    app.config.ui_animations = Some(false);
    assert!(app.run_action(Action::SplitRight));
    assert!(app.send_http_request(Some(0)));
    let _held = accept_request(&listener, "/slow");
    paint_once(&mut app);

    let [left, right] = app.hits.http_runs.as_slice() else {
        panic!("左右窗格均应显示请求按钮");
    };
    let (left, right) = (*left, *right);
    assert_eq!(app.editor.panes.focused, right.target.pane);
    assert_eq!(left.target.doc, right.target.doc);
    assert_eq!(left.target.line, right.target.line);
    assert_ne!(left.target, right.target);
    assert!(left.running && right.running);
    let center = |rect: Rect| (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let at = center(left.rect);
    #[cfg(unix)]
    let (left_sample, right_sample, left_before, right_before) = {
        let left_sample = (left.rect.x + 3.0, at.1);
        let right_sample = (right.rect.x + 3.0, center(right.rect).1);
        (
            left_sample,
            right_sample,
            pixel(&app, left_sample),
            pixel(&app, right_sample),
        )
    };
    app.on_mouse_move(at.0, at.1);
    app.overlays.tooltip.warm_active = true;
    paint_once(&mut app);
    assert_eq!(app.pointer.hover, Hover::HttpRun(left.target));
    assert_eq!(
        app.overlays.tooltip.last.borrow().as_ref().unwrap().1,
        "取消请求"
    );
    #[cfg(unix)]
    {
        assert_ne!(
            pixel(&app, left_sample),
            left_before,
            "后台窗格按钮应绘制悬停底色"
        );
        assert_eq!(
            pixel(&app, right_sample),
            right_before,
            "同请求的另一个按钮不应一起高亮"
        );
    }
    assert_eq!(app.editor.panes.focused, right.target.pane);

    app.open_path(&other);
    let right_at = center(right.rect);
    assert!(
        app.http_run_at(right_at.0, right_at.1).is_none(),
        "右侧加载新标签后旧停止命中立即失效"
    );
    paint(&mut app);
    let left_hit = app.http_run_at(at.0, at.1).unwrap();
    let right_hit = app.http_run_at(right_at.0, right_at.1).unwrap();
    assert!(left_hit.running && !right_hit.running);
    app.on_mouse_move(at.0, at.1);
    app.overlays.tooltip.warm_active = true;
    shoot_icon_state_if_asked(&mut app, "http-split-request-actions");
    assert_eq!(
        app.overlays.tooltip.last.borrow().as_ref().unwrap().1,
        "取消请求"
    );
    click(&mut app, at);
    assert_eq!(app.editor.panes.focused, left.target.pane);
    assert!(!app.http_busy());
    let _ = std::fs::remove_dir_all(&dir);
}
