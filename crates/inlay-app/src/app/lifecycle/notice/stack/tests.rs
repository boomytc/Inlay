//! `stack` 的测试：新提示排在上面、同一来源原地更新、相同内容只延长期限、超过上限时收起最早的
//! 一条、常驻的提示不受上限和到期影响、指针停留时推迟到期。

use super::*;

fn posted(text: &str, life: Option<u64>) -> Posted {
    Posted {
        key: None,
        kind: NoticeKind::Info,
        text: text.to_owned(),
        detail: None,
        action: None,
        life: life.map(Duration::from_secs),
    }
}

fn texts(notices: &Notices) -> Vec<&str> {
    notices
        .cards()
        .iter()
        .map(|card| card.text.as_str())
        .collect()
}

#[test]
fn a_source_keeps_one_notice_and_updates_it_in_place() {
    let now = Instant::now();
    let mut notices = Notices::default();
    let pinned = |text: &str| Posted {
        key: Some(NoticeKey::Copy),
        action: Some(NoticeAction::CancelCopy),
        ..posted(text, None)
    };
    let first = notices.post(pinned("10%"), now, None, None);
    notices.post(posted("saved", Some(5)), now, None, None);
    // 同一来源的更新留在原来的位置，编号不变。
    assert_eq!(notices.post(pinned("20%"), now, None, None), first);
    assert_eq!(texts(&notices), ["saved", "20%"]);
    assert!(notices.shows(NoticeKey::Copy));

    // 常驻的提示不会到期，由来源撤下。
    notices.expire(now + Duration::from_secs(60), None);
    assert_eq!(texts(&notices), ["20%"]);
    assert!(notices.dismiss(NoticeKey::Copy, None));
    assert!(!notices.shows(NoticeKey::Copy));
    assert!(!notices.dismiss(NoticeKey::Copy, None));
}

#[test]
fn taking_the_action_removes_the_notice() {
    let now = Instant::now();
    let mut notices = Notices::default();
    let with = Posted {
        action: Some(NoticeAction::GitOutput),
        ..posted("push failed", Some(10))
    };
    let id = notices.post(with, now, None, None);
    assert_eq!(notices.action(), Some(&NoticeAction::GitOutput));
    assert_eq!(notices.take_action(id), Some(NoticeAction::GitOutput));
    assert!(notices.get(id).is_none());
}

#[test]
fn timed_notices_enter_the_history_once() {
    let now = Instant::now();
    let mut notices = Notices::default();
    let busy = Posted {
        key: Some(NoticeKey::Copy),
        action: Some(NoticeAction::CancelCopy),
        ..posted("copying", None)
    };
    notices.post(busy, now, None, None);
    notices.post(posted("saved", Some(5)), now, None, None);
    notices.post(posted("saved", Some(5)), now, None, None);
    notices.post(posted("failed", Some(5)), now, None, None);
    let logged: Vec<&str> = notices.history().iter().map(|l| l.text.as_str()).collect();
    assert_eq!(logged, ["failed", "saved"]);

    for i in 0..HISTORY_LEN + 5 {
        notices.post(posted(&i.to_string(), Some(5)), now, None, None);
    }
    assert_eq!(notices.history().len(), HISTORY_LEN);
    assert_eq!(notices.history()[0].text, (HISTORY_LEN + 4).to_string());
}

#[test]
fn unseen_warnings_and_errors_are_missed_until_reviewed() {
    let now = Instant::now();
    let later = now + Duration::from_secs(60);
    let kinded = |kind, text: &str| Posted {
        kind,
        ..posted(text, Some(5))
    };
    let mut notices = Notices::default();
    // 一般的信息到期不算错过；关闭的、指针停留过的警告不算错过。
    notices.post(kinded(NoticeKind::Info, "copied"), now, None, None);
    let closed = notices.post(kinded(NoticeKind::Warning, "closed"), now, None, None);
    notices.close(closed, None);
    notices.post(kinded(NoticeKind::Warning, "seen"), now, None, None);
    notices.hold(now);
    notices.expire(later, None);
    assert_eq!(notices.missed(), None);

    // 未经查看即到期：记下最严重的种类。
    notices.post(kinded(NoticeKind::Error, "failed"), now, None, None);
    notices.post(kinded(NoticeKind::Warning, "partial"), now, None, None);
    notices.expire(later, None);
    assert_eq!(notices.missed(), Some(NoticeKind::Error));
    notices.reviewed();
    assert_eq!(notices.missed(), None);
}

#[test]
fn pinned_vs_stackable_partition_and_error_ack() {
    let now = Instant::now();
    let mut notices = Notices::default();
    notices.post(
        Posted {
            kind: NoticeKind::Info,
            ..posted("info-1", Some(5))
        },
        now,
        None,
        None,
    );
    notices.post(
        Posted {
            kind: NoticeKind::Error,
            ..posted("err-1", Some(5))
        },
        now,
        None,
        None,
    );
    notices.post(
        Posted {
            key: Some(NoticeKey::Copy),
            action: Some(NoticeAction::CancelCopy),
            ..posted("copying", None)
        },
        now,
        None,
        None,
    );

    let (pinned, stackable) = notices.partition();
    let pinned_texts: Vec<&str> = pinned.iter().map(|c| c.text.as_str()).collect();
    let stack_texts: Vec<&str> = stackable.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(pinned_texts, ["copying", "err-1"]);
    assert_eq!(stack_texts, ["info-1"]);

    // 悬停查看后错误标记不再属于未查看置顶，只留进行中的提示置顶。
    notices.mark_errors_seen();
    let (pinned, stackable) = notices.partition();
    assert_eq!(
        pinned.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
        ["copying"]
    );
    assert_eq!(
        stackable
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        ["err-1", "info-1"]
    );
}

#[test]
fn same_key_post_marks_morph_and_preserves_id() {
    let now = Instant::now();
    let mut notices = Notices::default();
    let (id, morphed) = notices.post_morphed(
        Posted {
            key: Some(NoticeKey::Connect),
            kind: NoticeKind::Info,
            action: Some(NoticeAction::CancelConnect),
            ..posted("Connecting", None)
        },
        now,
        None,
        None,
    );
    assert!(!morphed);

    let (id2, morphed2) = notices.post_morphed(
        Posted {
            key: Some(NoticeKey::Connect),
            kind: NoticeKind::Done,
            action: None,
            ..posted("Connected", Some(5))
        },
        now,
        None,
        None,
    );
    assert_eq!(id2, id);
    assert!(morphed2);
    let card = notices.get(id).unwrap();
    assert_eq!(card.prev_kind, Some(NoticeKind::Info));
    assert_eq!(card.kind, NoticeKind::Done);
}

#[test]
fn notice_hover_debounce_and_swipe_dismiss_respect_busy_protection() {
    use crate::app::{App, Hover};
    use inlay_config::Config;
    use inlay_editor::Editor;

    let mut app = App::for_test(Editor::default(), Config::default());
    app.notify(NoticeKind::Info, "normal");
    let normal_id = app.notices.top().unwrap().id;

    // 悬停展开并清除防抖，离开进入 120ms 防抖。
    app.set_hover(Hover::Notice(normal_id));
    assert!(app.notices.expanded);
    app.set_hover(Hover::None);
    assert!(app.notices.expanded);
    let collapse_at = app.notices.collapse_at.expect("离开提示应设置 120ms 防抖");
    app.notice_tick(collapse_at - Duration::from_millis(10));
    assert!(app.notices.expanded);
    app.notice_tick(collapse_at + Duration::from_millis(1));
    assert!(!app.notices.expanded);

    // 非进行中提示右滑超过 72px 关闭；不足阈值回弹。
    app.notices.drag_offset = Some((normal_id, 40.0));
    app.finish_notice_drag(normal_id, 0.0);
    assert!(app.notices.get(normal_id).is_some());

    app.notices.drag_offset = Some((normal_id, 75.0));
    app.finish_notice_drag(normal_id, 0.0);
    assert!(app.notices.get(normal_id).is_none());

    // 进行中提示即使右滑超过阈值或高速度也不关闭（受保护）。
    app.pin_notice(NoticeKey::Copy, "Copying", NoticeAction::CancelCopy);
    let busy_id = app.notices.top().unwrap().id;
    app.notices.drag_offset = Some((busy_id, 120.0));
    app.finish_notice_drag(busy_id, 900.0);
    assert!(app.notices.get(busy_id).is_some());
}
