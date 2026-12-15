import assert from "node:assert/strict";
import { mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { compare, lookup, record, validate } from "./prebuild.mjs";
import { serverSystems } from "./servers.mjs";

const repo = "owner/project", sha = "d".repeat(40);
const source = { repo, sha, workflow: "servers.yml", run: 123, attempt: 2 };

test("only a complete, same-run server bundle with matching bytes may be used", t => {
  const dir = mkdtempSync(join(tmpdir(), "inlay-prebuilt-"));
  t.after(() => rmSync(dir, { recursive: true }));
  for (const system of serverSystems) writeFileSync(join(dir, "inlay-server-" + system), system);
  record(dir, source);
  const verified = validate(dir, source);
  assert.equal(verified.split(" ").length, 6);
  for (const change of [{ repo: "fork" }, { sha: "x" }, { attempt: 1 }, { workflow: "ci.yml" }, { run: 9 }]) {
    assert.throws(() => validate(dir, { ...source, ...change }));
  }
  const file = join(dir, "inlay-server-" + serverSystems[0]);
  writeFileSync(file, "X".repeat(serverSystems[0].length));
  assert.throws(() => validate(dir, source), /SHA-256/);
  writeFileSync(file, "");
  assert.throws(() => validate(dir, source), /empty/);
  renameSync(file, file + ".old");
  assert.throws(() => validate(dir, source), /set/);
  assert.match(compare(verified, verified, true), /Reused/);
  assert.match(compare(verified, undefined, false), /source/);
  assert.match(compare(verified, verified, false), /matched/);
  assert.match(compare(verified, "different", false), /warning/);
  assert.throws(() => compare(verified, "different", true));
});

test("ignore incomplete, expired, cancelled, foreign and superseded prebuilds", async () => {
  const repository = { full_name: repo, id: 7 };
  const run = {
    repository, head_repository: repository, event: "push", head_branch: "main", head_sha: sha,
    path: ".github/workflows/servers.yml", status: "completed", conclusion: "success",
    id: source.run, run_number: 51, run_attempt: source.attempt,
  };
  const origin = { id: run.id, head_sha: sha, head_branch: "main", repository_id: 7, head_repository_id: 7 };
  const artifact = {
    id: 53, name: "inlay-servers-2", expired: false, digest: "sha256:" + "f".repeat(64), workflow_run: origin,
  };
  const check = (arts, override = {}) => lookup(sha, repo, async path => path.startsWith("workflows/")
    ? { total_count: 1, workflow_runs: [{ ...run, ...override }] }
    : { total_count: arts.length, artifacts: arts });
  assert.deepEqual(await check([artifact]), { id: 53, run: run.id, attempt: run.run_attempt });
  await assert.rejects(check([]));
  await assert.rejects(check([artifact, artifact]));
  for (const override of [{ conclusion: "cancelled" }, { status: "in_progress" }, { run_attempt: 3 }]) {
    await assert.rejects(check([artifact], override));
  }
  for (const fault of [
    { expired: true }, { digest: null }, { name: "other" },
    ...[{ id: 5 }, { head_sha: "other" }, { head_repository_id: 8 }, { head_branch: "other" }]
      .map(change => ({ workflow_run: { ...origin, ...change } })),
  ]) await assert.rejects(check([{ ...artifact, ...fault }]));
});
