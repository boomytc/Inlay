//! 测试只验证派发当时的磁盘版本。按工作区根目录保守失效，不推测语言级依赖。
use super::*;
use std::collections::HashSet;

fn input(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    if relative.iter().any(|part| {
        matches!(
            part.to_str(),
            Some(
                ".git"
                    | "target"
                    | "node_modules"
                    | "__pycache__"
                    | ".pytest_cache"
                    | ".venv"
                    | "venv"
            )
        )
    }) {
        return false;
    }
    matches!(
        relative.extension().and_then(|s| s.to_str()),
        Some(
            "rs" | "py"
                | "pyi"
                | "go"
                | "proto"
                | "c"
                | "cpp"
                | "h"
                | "s"
                | "toml"
                | "mod"
                | "sum"
                | "lock"
                | "cfg"
                | "ini"
                | "yaml"
                | "yml"
                | "json"
                | "sql"
                | "ts"
                | "js"
                | "tsx"
                | "jsx"
        )
    ) || matches!(
        relative.file_name().and_then(|s| s.to_str()),
        Some("Makefile" | "go.work" | "requirements.txt" | "Pipfile" | "Pipfile.lock")
    )
}

impl Case {
    pub(super) fn stale(&self, suite: &Suite) -> bool {
        self.tested.is_some_and(|stamp| {
            suite.versions.get(&self.root) != Some(&stamp) || suite.dirty_roots.contains(&self.root)
        })
    }
}

impl Suite {
    pub(in crate::app) fn has_runs(&self) -> bool {
        !self.versions.is_empty()
    }
}

impl App {
    pub(in crate::app) fn test_sources_changed(&mut self, rescan: bool, paths: &[PathBuf]) {
        let mut changed = false;
        let suite = &mut self.checks.suite;
        if suite.versions.is_empty() {
            return;
        }
        // 重命名/移走整个目录时，文件系统可能只报告目录自身。
        for (root, stamp) in &mut suite.versions {
            if rescan
                || paths.iter().any(|p| {
                    input(root, p)
                        || (p != root
                            && p.starts_with(root.as_path())
                            && suite
                                .tested_paths
                                .range(p.clone()..)
                                .next()
                                .is_some_and(|tested| tested.starts_with(p)))
                })
            {
                *stamp = stamp.wrapping_add(1);
                changed = true;
            }
        }
        if changed && self.checks.open && self.checks.tests {
            self.checks.dirty = true;
            self.request_redraw();
        }
    }
    pub(in crate::app) fn test_source_saved(&mut self, id: inlay_editor::DocumentId) {
        if !self.checks.suite.versions.is_empty()
            && let Some(path) = self.editor.document(id).and_then(|d| d.path.clone())
        {
            self.test_sources_changed(false, &[path]);
        }
    }
    pub(in crate::app) fn refresh_test_inputs(&mut self) {
        let suite = &mut self.checks.suite;
        if suite.versions.is_empty() {
            return;
        }
        let dirty: HashSet<_> = suite
            .versions
            .keys()
            .filter(|root| {
                self.editor
                    .documents
                    .iter()
                    .any(|d| d.is_dirty() && d.path.as_ref().is_some_and(|p| input(root, p)))
            })
            .cloned()
            .collect();
        if dirty != suite.dirty_roots {
            suite.dirty_roots = dirty;
            self.checks.dirty = true;
        }
    }
    #[cfg(test)]
    pub(in crate::app) fn seed_passing_test(&mut self, root: &Path) {
        let suite = &mut self.checks.suite;
        discover_file(
            root,
            &root.join("probe_test.go"),
            "func TestRun(t *testing.T) {}",
            &mut suite.cases,
        );
        let batch = commands(&suite.cases)[0].tests.clone().unwrap();
        suite.dispatch(&batch);
        suite.record(&batch, "--- PASS: TestRun (0.01s)", Some(10), false, false);
        suite.active = None;
    }

    pub(in crate::app) fn rerun_last_tests(&mut self) {
        let last = self.checks.suite.last.clone();
        if last.ids.is_empty() {
            self.flash(t!("checks-no-last"));
            return;
        }
        self.rerun_test_batch(&last);
    }

    pub(in crate::app) fn unverified_sources<'a>(
        &self,
        paths: impl Iterator<Item = &'a PathBuf>,
        partial: &HashSet<&PathBuf>,
    ) -> Vec<String> {
        let suite = &self.checks.suite;
        let mut stale = HashSet::new();
        for c in &suite.cases {
            if c.tested.is_some()
                && (c.stale(suite) || matches!(c.state, Outcome::Unknown | Outcome::Failed))
            {
                stale.insert(&c.root);
            }
        }
        paths
            .filter(|path| {
                stale.iter().any(|root| input(root, path))
                    || (partial.contains(*path)
                        && suite.versions.keys().any(|root| input(root, path)))
            })
            .map(|path| {
                self.relative_path(path)
                    .unwrap_or_else(|| path.display().to_string())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_versions_include_real_build_packages_and_removed_source_directories() {
        let mut app = App::for_test(Default::default(), Default::default());
        let root = Path::new("repo");
        app.seed_passing_test(root);
        app.test_sources_changed(false, &[root.join("src/build/helpers.rs")]);
        assert!(app.checks.suite.cases[0].stale(&app.checks.suite));
        let suite = &mut app.checks.suite;
        suite.cases[0].path = root.join("pkg/probe_test.go");
        let batch = commands(&suite.cases)[0].tests.clone().unwrap();
        suite.dispatch(&batch);
        app.test_sources_changed(false, &[root.join("pkg")]);
        assert!(app.checks.suite.cases[0].stale(&app.checks.suite));
    }

    #[test]
    fn test_versions_expire_during_a_run_and_ignore_other_roots_and_build_output() {
        let mut app = App::for_test(Default::default(), Default::default());
        let root = Path::new("repo");
        let path = root.join("test_math.py");
        let suite = &mut app.checks.suite;
        discover_file(root, &path, "def test_add(): pass", &mut suite.cases);
        let batch = commands(&suite.cases)[0].tests.clone().unwrap();
        suite.dispatch(&batch);
        app.test_sources_changed(
            false,
            &[root.join("target/gen.rs"), PathBuf::from("other/math.py")],
        );
        assert!(!app.checks.suite.cases[0].stale(&app.checks.suite));
        app.test_sources_changed(false, &[root.join("math.py")]);
        app.checks.suite.record(
            &batch,
            "test_math.py::test_add PASSED",
            Some(1),
            false,
            false,
        );
        assert!(app.checks.suite.cases[0].stale(&app.checks.suite));
        assert_eq!(
            app.unverified_sources([&path].into_iter(), &HashSet::new())
                .len(),
            1
        );
        app.checks.suite.dispatch(&batch);
        app.checks.suite.record(
            &batch,
            "test_math.py::test_add PASSED",
            Some(2),
            false,
            false,
        );
        assert!(
            app.unverified_sources([&path].into_iter(), &HashSet::new())
                .is_empty()
        );
        app.test_sources_changed(true, &[]);
        assert!(app.checks.suite.cases[0].stale(&app.checks.suite));
    }
}
