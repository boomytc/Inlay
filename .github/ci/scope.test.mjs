import assert from "node:assert/strict";
import { test } from "node:test";
import { changes, classify, checkLinks } from "./scope.mjs";
import { checkNotes } from "../../release/common/notes.mjs";

test("only audited, docs-only PRs opt out of the three platforms", () => {
  const docs = ["README.md", "README.en.md", "release/notes/en.md", "release/notes/zh-cn.md"];
  assert.deepEqual(classify(docs, "pull_request", "20"), { docsOnly: true, light: true });
  for (const n of [undefined, "", "19", "true", "20.1"]) assert.equal(classify(docs, "pull_request", n).light, false);
  for (const event of ["push", "workflow_dispatch"]) assert.equal(classify(docs, event, 100).light, false);
  for (const paths of [[], ...["VERSION", "Cargo.lock", "build.rs", "crates/a/help.md",
    "docs/test.md", "assets/app.png", ".github/workflows/ci.yml", "README.md\nother"].map(p => [...docs, p])]) {
    assert.equal(classify(paths, "pull_request", 100).light, false);
  }
});

test("a complete diff includes the deleted side of moves and falls back on missing history", () => {
  const before = "a".repeat(40), after = "b".repeat(40), fork = "c".repeat(40);
  const run = (merge, ...args) => {
    if (args[0] === "merge-base") return merge;
    assert.deepEqual(args, ["diff", "--no-renames", "--name-only", "-z", merge, after, "--"]);
    return "old.rs\0README.md\0";
  };
  const push = { before, after };
  assert.deepEqual(changes("push", push, run.bind(null, before)), ["old.rs", "README.md"]);
  const pr = { pull_request: { base: { sha: before }, head: { sha: after } } };
  assert.deepEqual(changes("pull_request", pr, run.bind(null, fork)), ["old.rs", "README.md"]);
  assert.deepEqual(changes("push", push, run.bind(null, fork)), []);
  for (const fault of [{ forced: true }, { created: true }, { before: "0".repeat(40) }, { after: "?" }]) {
    assert.deepEqual(changes("push", { ...push, ...fault }, run.bind(null, before)), []);
  }
  assert.deepEqual(changes("push", push, () => { throw new Error("shallow"); }), []);
});

test("release documents must agree and README links must resolve locally", () => {
  const a = "## 26.1215.1 · 2026-12-15", b = "## 26.1214.1 · 2026-12-14";
  const both = [a, b].join("\n\n");
  checkNotes([both, both], "26.1215.1");
  for (const text of [a, b, b + "\n" + a, a + "\n" + a, "## invalid"]) {
    assert.throws(() => checkNotes([both, text], "26.1215.1"));
  }
  checkLinks('## 部分 A\n[local](#部分-a) <a href="LICENSE">[site](https://example.org)');
  for (const url of ["file-that-does-not-exist", "#missing", "", "https://", "../VERSION"]) {
    assert.throws(() => checkLinks("[link](" + url + ")"));
  }
});
