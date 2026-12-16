use super::*;
use inlay_modules::Capability;
#[test]
fn declarations_are_complete() {
    check().unwrap();
    assert_eq!(
        Builtin::Notebook.spec().permissions,
        &[Permission::Snapshot]
    );
    assert!(ModuleSpec::extension("private.new", vec![Capability::Command]).is_none());
    assert!(ModuleSpec::extension("inlay.fake", vec![Capability::Language]).is_none());
}
#[test]
fn only_one_activation_and_no_stale_completions() {
    let host = Host::default();
    let request = |retry| {
        host.activate(
            Modules::default(),
            Builtin::Notebook,
            Scope::Document(1, 4),
            Capability::Preview,
            Permission::Snapshot,
            retry,
        )
    };
    let (first, leader) = request(false).unwrap();
    assert!(leader);
    let (second, leader) = request(false).unwrap();
    assert!(!leader);
    let ticket = first.ticket(2);
    assert!(second.ready());
    assert!(first.accepts(&ticket, 2));
    assert!(!first.accepts(&ticket, 3));
    drop(second);
    assert!(!ticket.cancelled());
    first.fail("invalid".into());
    assert!(ticket.cancelled());
    assert_eq!(host.diagnostics("1")[0].phase, Phase::Failed);
    assert!(matches!(request(false), Err(ModuleError::Failed(_))));
    let next = request(true).unwrap().0;
    drop(first);
    assert!(!next.accepts(&ticket, 2));
    assert_eq!(host.diagnostics("1").len(), 1);
    drop(next);
    assert!(host.diagnostics("1").is_empty());
}
#[test]
fn extension_upgrade_and_uninstall() {
    let host = Host::default();
    let s = ModuleSpec::extension("test.theme", vec![Capability::Theme]).unwrap();
    host.installations([(s.clone(), "1".into(), "first".into())])
        .unwrap();
    let old = host.extension(&s.id).unwrap().0.ticket(0);
    assert!(old.cancelled());
    let owner = host.extension(&s.id).unwrap().0;
    host.installations([(s.clone(), "2".into(), "second".into())])
        .unwrap();
    assert_eq!(owner.phase(), Phase::Released);
    let next = host.extension(&s.id).unwrap().0;
    host.installations([]).unwrap();
    assert_eq!(next.phase(), Phase::Released);
    assert!(host.extension(&s.id).is_err());
}
#[test]
fn disabled_denied_and_scoped_release() {
    let host = Host::default();
    let settings = Modules::default();
    assert!(matches!(
        host.activate(
            settings,
            Builtin::Terminal,
            Scope::Window(0),
            Capability::Service,
            Permission::Process,
            false
        ),
        Err(ModuleError::Disabled)
    ));
    assert!(matches!(
        host.activate(
            settings,
            Builtin::Notebook,
            Scope::Application,
            Capability::Preview,
            Permission::Process,
            false
        ),
        Err(ModuleError::Denied)
    ));
    for n in 0..100 {
        let cleaned = Rc::new(Cell::new(false));
        let (instance, _) = host
            .activate(
                settings,
                Builtin::Markdown,
                Scope::Document(0, n),
                Capability::Preview,
                Permission::Snapshot,
                false,
            )
            .unwrap();
        let slot = instance.try_own(cleaned.clone(), |c| c.set(true)).unwrap();
        let ticket = instance.ticket(1);
        drop(instance);
        assert_eq!(host.diagnostics("1")[0].resources, 1);
        drop(slot);
        assert!(cleaned.get() && ticket.cancelled());
        assert!(host.diagnostics("1").is_empty());
    }
}

#[test]
fn revoke_closes_admission_first_and_waits_for_borrowed_resources() {
    let host = Host::default();
    let scope = Scope::Document(7, 4);
    let request = || {
        host.activate(
            Modules::default(),
            Builtin::Notebook,
            scope,
            Capability::Preview,
            Permission::Snapshot,
            false,
        )
    };
    let owner = request().unwrap().0;
    let job = owner.try_own(12, |_| {}).unwrap();
    let cleanup = Rc::new(Cell::new(0));
    let once = cleanup.clone();
    let observation = host.clone();
    let subscription = owner
        .on_release(move || {
            assert_eq!(observation.diagnostics("")[0].phase, Phase::Releasing);
            observation.close_scope(scope);
            once.set(once.get() + 1);
        })
        .unwrap();
    let ticket = owner.ticket(0);
    host.close_window(7);
    assert!(ticket.cancelled());
    assert_eq!(cleanup.get(), 1);
    assert_eq!(host.diagnostics("")[0].resources, 1);
    assert!(matches!(
        owner.try_own(4, |_| {}),
        Err(ModuleError::Releasing)
    ));
    assert!(matches!(request(), Err(ModuleError::Releasing)));
    drop(subscription);
    drop(job);
    assert!(host.diagnostics("").is_empty());
    assert_eq!(owner.phase(), Phase::Released);
    let now = request().unwrap().0;
    assert!(matches!(
        owner.on_release(|| {}),
        Err(ModuleError::Released)
    ));
    assert!(now.ready());
    assert_eq!(cleanup.get(), 1);
}
#[test]
fn ending_a_window_forgets_its_errors_and_preserves_neighbors() {
    let host = Host::default();
    let req = |id| {
        host.activate(
            Modules {
                terminal: true,
                ..Default::default()
            },
            Builtin::Terminal,
            Scope::Window(id),
            Capability::Service,
            Permission::Process,
            false,
        )
        .unwrap()
        .0
    };
    let survivor = req(100);
    for win in 0..100 {
        let old = req(win);
        old.fail("stopped".into());
        host.close_window(win);
    }
    assert_eq!(host.diagnostics("").len(), 1);
    let cancelled = Rc::new(Cell::new(false));
    let c = cancelled.clone();
    let _guard = survivor.on_release(move || c.set(true)).unwrap();
    drop(host);
    assert!(cancelled.get());
    assert_eq!(survivor.phase(), Phase::Released);
}

#[test]
fn actual_worker_exit_controls_reactivation_even_after_the_ui_lets_go() {
    let host = Host::default();
    let request = || {
        host.activate(
            Modules {
                terminal: true,
                ..Default::default()
            },
            Builtin::Terminal,
            Scope::Window(3),
            Capability::Service,
            Permission::Process,
            true,
        )
    };
    let owner = request().unwrap().0;
    let task = owner.background().unwrap();
    let other = owner.background().unwrap();
    let ticket = owner.ticket(1);
    drop(owner);
    assert!(ticket.cancelled());
    assert!(matches!(request(), Err(ModuleError::Releasing)));
    assert_eq!(host.diagnostics("")[0].resources, 2);
    std::thread::spawn(move || drop(task)).join().unwrap();
    assert_eq!(host.diagnostics("")[0].resources, 1);
    assert!(matches!(request(), Err(ModuleError::Releasing)));
    drop(other);
    assert!(host.diagnostics("").is_empty());
    assert!(request().unwrap().1);
}

#[test]
fn actually_loaded_revision_controls_extension_instances() {
    let host = Host::default();
    let spec = ModuleSpec::extension("local.theme", vec![Capability::Theme]).unwrap();
    let snapshot = |key: &str| (spec.clone(), "1.0.0".to_owned(), key.to_owned());
    host.installations([snapshot("old")]).unwrap();
    let handle = host.extension(&spec.id).unwrap().0;
    let t = handle.ticket(1);
    host.installations([snapshot("old")]).unwrap();
    assert!(!t.cancelled());
    assert!(
        host.installations([snapshot("bad"), snapshot("other")])
            .is_err()
    );
    assert!(!t.cancelled());
    host.installations([snapshot("new")]).unwrap();
    assert!(t.cancelled());
    assert!(host.extension(&spec.id).unwrap().1);
}

#[test]
fn typed_capability_cannot_be_swapped_for_another_one() {
    let host = Host::default();
    let req = |cap| {
        host.acquire(
            Modules::default(),
            Builtin::Notebook,
            Scope::Document(4, 3),
            cap,
            Permission::Snapshot,
        )
    };
    assert!(matches!(req(Capability::Tool), Err(ModuleError::Denied)));
    assert!(req(Capability::Preview).is_ok());
}
