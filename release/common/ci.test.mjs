import assert from "node:assert/strict";
import { test } from "node:test";
import { releaseRef, requiredJobs, verifyCI } from "./ci.mjs";

const sha = "a".repeat(40), repo = "owner/project";
const run = {
  id: 5, run_number: 4, run_attempt: 2, status: "completed", conclusion: "success",
  event: "push", path: ".github/workflows/ci.yml", head_branch: "main", head_sha: sha,
  repository: { full_name: repo }, head_repository: { full_name: repo },
};
const jobs = requiredJobs.map(name => ({
  name, run_id: run.id, run_attempt: 2, head_sha: sha, status: "completed", conclusion: "success",
}));

function check(runs, results = jobs) {
  return verifyCI(sha, repo, async path => {
    if (path === "workflows/ci.yml/runs?branch=main&event=push&head_sha=" + sha + "&per_page=100") {
      return { total_count: runs.length, workflow_runs: runs };
    }
    assert.equal(path, "runs/5/attempts/2/jobs?per_page=100");
    return { total_count: results.length, jobs: results };
  });
}

test("release checks the latest main push, workflow, repository and exact commit", async () => {
  assert.equal(await check([run]), run);
  await assert.rejects(check([]));
  for (const fault of [
    { path: "other" }, { head_branch: "other" }, { event: "pull_request" }, { head_sha: "b".repeat(40) },
    { repository: { full_name: "fork" } }, { head_repository: { full_name: "fork" } },
    { conclusion: "failure" }, { conclusion: "cancelled" }, { status: "in_progress" }, { status: "queued" },
  ]) await assert.rejects(check([run, { ...run, run_number: 5, ...fault }]));
});

test("all four jobs must pass together, including after reruns", async () => {
  for (const fault of [
    { conclusion: "skipped" }, { conclusion: "cancelled" }, { conclusion: "failure" },
    { status: "in_progress" }, { run_attempt: 1 }, { head_sha: "b".repeat(40) }, { run_id: 1 },
  ]) await assert.rejects(check([run], [{ ...jobs[0], ...fault }, ...jobs.slice(1)]));
  for (const job of jobs) await assert.rejects(check([run], jobs.filter(j => j !== job)));
  await assert.rejects(check([run], [...jobs, jobs[0]]));
});

test("main is rehearsal only and both notes must match the tag", () => {
  const ref = "refs/tags/v26.1215.1", version = "26.1215.1", title = "## 26.1215.1 · 2026-12-15";
  const args = { ref, version, publish: true, notes: [title, title] };
  releaseRef(args);
  releaseRef({ ...args, ref: "refs/heads/main", publish: false });
  for (const fault of [
    { ref: "refs/heads/main" }, { ref: "refs/heads/dev", publish: false }, { publish: undefined },
    { ref: "refs/tags/v26.1214.1" }, { notes: [title] }, { notes: [title, "## 26.1214.1 · 2026-12-15\n" + title] },
  ]) assert.throws(() => releaseRef({ ...args, ...fault }));
});
