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
    host.extensions([(s.clone(), "1".into())]).unwrap();
    let old = host.extension(&s.id).unwrap().0.ticket(0);
    assert!(old.cancelled());
    let owner = host.extension(&s.id).unwrap().0;
    host.extensions([(s.clone(), "2".into())]).unwrap();
    assert_eq!(owner.phase(), Phase::Released);
    let next = host.extension(&s.id).unwrap().0;
    host.extensions([]).unwrap();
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
                Permission::Snapshot,
                false,
            )
            .unwrap();
        let slot = instance.own(cleaned.clone(), |c| c.set(true));
        let ticket = instance.ticket(1);
        drop(instance);
        assert_eq!(host.diagnostics("1")[0].resources, 1);
        drop(slot);
        assert!(cleaned.get() && ticket.cancelled());
        assert!(host.diagnostics("1").is_empty());
    }
}
