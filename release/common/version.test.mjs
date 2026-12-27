import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { checkTag } from "./ci.mjs";
import { numericVersion } from "./config.mjs";
import { checkNotes, noteFiles } from "./notes.mjs";
import { prepareVersion, previousRelease } from "./prepare-version.mjs";
import { calendarVersion, nextVersion, releaseDate, workspaceVersion } from "./version.mjs";

test("only valid dated releases fit the installer, including zero-padded months", () => {
  assert.equal(numericVersion("26.1227.10"), "26.1227.10");
  assert.equal(numericVersion("27.0101.1"), "27.101.1");
  assert.equal(calendarVersion("28.0229.1").date, "2028-02-29");
  for (const v of ["0.0.107", "26.031.1", "26.0229.1", "26.1331.1", "26.1227.0",
    "26.1227.01", "26.1227.65536", "26.1227.1-beta", "26.1227.1+build", "v26.1227.1"]) {
    assert.throws(() => numericVersion(v));
  }
});

test("midnight in Beijing resets the counter, including on New Year's Day", () => {
  const midnight = "2026-12-31T16:00:00Z";
  assert.equal(releaseDate(new Date(midnight)), "2027-01-01");
  assert.equal(nextVersion("26.1231.9", "2026-12-31"), "26.1231.10");
  checkTag("26.1231.10", "26.1231.9", "2026-12-31T15:59:59Z");
  checkTag("27.0101.1", "26.1231.10", midnight);
  assert.throws(() => checkTag("26.1231.11", "26.1231.10", midnight));
  assert.throws(() => checkTag("27.0101.2", "26.1231.10", midnight));
  assert.throws(() => nextVersion("27.0101.1", "2026-12-31"));
});

test("both translations must agree with the date and consecutive release numbers", () => {
  for (const heading of ["## 0.0.107 · 2026-12-26", "## 26.1227.1 · 2026-12-26",
    "## 26.1227.2 · 2026-12-27", "## Unreleased"]) {
    assert.throws(() => checkNotes([heading, heading]));
  }
});

test("only pushed tags count, preparation is repeatable and protects published notes", t => {
  const dir = mkdtempSync(join(tmpdir(), "inlay-version-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd: dir, stdio: "pipe" });
  git("init", "-q", "--initial-branch=main");
  git("init", "-q", "--bare", "remote.git");
  git("remote", "add", "origin", join(dir, "remote.git"));
  mkdirSync(join(dir, "release/notes"), { recursive: true });
  const write = (file, data) => writeFileSync(join(dir, file), data);
  const read = file => readFileSync(join(dir, file), "utf8");
  const first = "## 26.1227.1 · 2026-12-27\n\n- First\n";
  write("VERSION", "26.1227.1\n");
  for (const path of noteFiles) write(path, first);
  git("add", "VERSION", "release");
  git("-c", "user.name=test", "-c", "user.email=test@example.org", "commit", "--no-gpg-sign", "-qm", "release");
  git("tag", "v26.1227.1");
  const prepare = () => prepareVersion(dir, "2026-12-27");
  assert.equal(prepare(), "26.1227.1");
  assert.equal(prepare(), "26.1227.1");
  git("push", "origin", "v26.1227.1");
  assert.equal(previousRelease(dir, ".", "26.1227.1"), undefined);
  assert.throws(prepare, /Unreleased/);
  write(noteFiles[0], "## Unreleased\n\n- Second\n\n" + first);
  write(noteFiles[1], "## Unreleased\n\n" + first);
  assert.throws(prepare, /Missing release entry/);
  assert.equal(workspaceVersion(dir), "26.1227.1");
  assert.ok(read(noteFiles[0]).startsWith("## Unreleased"));
  write(noteFiles[1], read(noteFiles[0]));
  assert.equal(prepare(), "26.1227.2");
  assert.equal(prepare(), "26.1227.2");
  assert.equal(prepareVersion(dir, "2026-12-28"), "26.1228.1");
  for (const file of noteFiles) assert.equal(read(file), "## 26.1228.1 · 2026-12-28\n\n- Second\n\n" + first);
});
