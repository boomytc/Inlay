use super::*;

#[test]
fn a_cursor_in_a_helper_does_not_run_the_previous_test() {
    let mut cases = Vec::new();
    let root = Path::new("project");
    discover_file(
        root,
        &root.join("test_probe.py"),
        "def test_read():\n    assert True\n\ndef helper():\n    pass",
        &mut cases,
    );
    assert_eq!(cases[0].last_line, 1);
}

#[test]
fn delayed_test_output_cannot_overwrite_a_newer_batch() {
    let root = Path::new("project");
    let mut suite = Suite::default();
    discover_file(
        root,
        &root.join("calc_test.go"),
        "func TestRead(t *testing.T) {}",
        &mut suite.cases,
    );
    let batch = || commands(&suite.cases)[0].tests.clone().unwrap();
    let (old, current) = (batch(), batch());
    suite.dispatch(&old);
    suite.dispatch(&current);
    suite.record(
        &current,
        "--- PASS: TestRead (0.01s)",
        Some(10),
        false,
        false,
    );
    suite.record(&old, "--- FAIL: TestRead (0.05s)", Some(50), true, false);
    assert_eq!(suite.cases[0].state, Outcome::Passed);
    assert_eq!(suite.last_elapsed, Some(10));
}

#[test]
fn pytest_matches_full_nodes_with_spaces_and_parameter_values() {
    let root = Path::new("project");
    let mut suite = Suite::default();
    for file in ["test_a.py", "my [folder]/test_a.py"] {
        discover_file(
            root,
            &root.join(file),
            "def test_read(): pass",
            &mut suite.cases,
        );
    }
    let batch = commands(&suite.cases)[0].tests.clone().unwrap();
    suite.dispatch(&batch);
    suite.record(&batch, "test_a.py::test_read PASSED [ 33%]\nmy [folder]/test_a.py::test_read[hello world] FAILED [ 66%]\nmy [folder]/test_a.py::test_read[another input] PASSED [100%]", None,true,false);
    assert_eq!(suite.cases[0].state, Outcome::Passed);
    assert_eq!(suite.cases[1].state, Outcome::Failed);
}

#[test]
fn cargo_tests_with_identical_names_are_scoped_to_their_target() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (path, flag, expected) in [
        ("src/lib.rs", "--lib", "same"),
        ("src/main.rs", "--bin inlay-app", "same"),
        ("src/bin/tool.rs", "--bin tool", "same"),
        ("src/bin/tool/main.rs", "--bin tool", "same"),
        ("src/nested/lib.rs", "--lib", "nested::lib::same"),
        ("tests/flow.rs", "--test flow", "same"),
    ] {
        let mut cases = Vec::new();
        discover_file(root, &root.join(path), "#[test] fn same() {}", &mut cases);
        assert_eq!(
            commands(&cases)[0].config.args.join(" "),
            format!("{flag} -- --exact {expected}")
        );
    }
}

#[test]
fn failed_or_incomplete_test_process_cannot_leave_only_green_results() {
    let root = Path::new("repo");
    let mut suite = Suite::default();
    discover_file(
        root,
        &root.join("test_sample.py"),
        "def test_read(): pass",
        &mut suite.cases,
    );
    for (failed, truncated) in [(true, false), (false, true)] {
        let batch = commands(&suite.cases)[0].tests.clone().unwrap();
        suite.dispatch(&batch);
        suite.record(
            &batch,
            "test_sample.py::test_read[1] PASSED [50%]",
            None,
            failed,
            truncated,
        );
        assert_eq!(suite.cases[0].state, Outcome::Unknown);
        assert!(!suite.cases[0].detail.is_empty());
    }
}

#[test]
fn an_old_selection_cannot_run_or_credit_a_different_test_target() {
    let root = Path::new("project");
    let mut suite = Suite::default();
    discover_file(
        root,
        &root.join("calc_test.go"),
        "func TestRead(t *testing.T) {}",
        &mut suite.cases,
    );
    let old = commands(&suite.cases)[0].tests.clone().unwrap();
    assert!(old.matcher()(&suite.cases[0]));
    suite.cases[0].folder = root.join("other");
    assert!(!old.matcher()(&suite.cases[0]));
    suite.dispatch(&old);
    suite.record(&old, "--- PASS: TestRead (0.01s)", Some(10), false, false);
    assert_eq!(suite.cases[0].state, Outcome::Unknown);
    assert_eq!(suite.cases[0].tested, None);
}
