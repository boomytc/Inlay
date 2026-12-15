// Only a successful push to main can vouch for release inputs. Never use an
// unfiltered check name, a pull request run or the last *successful* attempt.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { workspaceVersion } from "./version.mjs";

export const requiredJobs = [
  "Format, Clippy & Docs", "Test (ubuntu-latest)", "Test (macos-latest)", "Test (windows-latest)",
];

export function releaseRef({ ref, version, publish, notes }) {
  assert.ok(typeof publish === "boolean");
  assert.ok(ref === "refs/tags/v" + version || (!publish && ref === "refs/heads/main"),
    "Publication requires tag v" + version + ". Rehearsals also allow main.");
  assert.equal(notes.length, 2);
  for (const note of notes) {
    assert.equal(/^## (\S+) · \d{4}-\d\d-\d\d$/m.exec(note.trimStart().split(/\r?\n/)[0])?.[1],
      version, "First release note must match VERSION");
  }
}

export async function github(path) {
  const { GITHUB_REPOSITORY: repo, GITHUB_TOKEN: token } = process.env;
  assert.ok(token && repo, "Missing Actions credentials");
  const res = await fetch("https://api.github.com/repos/" + repo + "/actions/" + path, {
    headers: { Authorization: "Bearer " + token, Accept: "application/vnd.github+json" },
    signal: AbortSignal.timeout(30_000),
  });
  if (!res.ok) throw new Error("Actions lookup " + path + " failed: " + res.status);
  return res.json();
}

export async function trustedRun(workflow, sha, repo, api = github) {
  assert.match(sha, /^[0-9a-f]{40}$/);
  const { workflow_runs: runs, total_count: count } = await api(
    "workflows/" + workflow + "/runs?branch=main&event=push&head_sha=" + sha + "&per_page=100");
  assert.ok(count > 0 && count === runs.length, "No unambiguous main push for " + workflow + " at " + sha);
  const run = runs.sort((a, b) => b.run_number - a.run_number)[0];
  assert.equal(run.path, ".github/workflows/" + workflow);
  assert.equal(run.repository.full_name, repo);
  assert.equal(run.head_repository.full_name, repo);
  assert.equal(run.head_branch, "main");
  assert.equal(run.head_sha, sha);
  assert.equal(run.event, "push");
  for (const n of [run.id, run.run_number, run.run_attempt]) assert.ok(Number.isSafeInteger(n) && n > 0);
  assert.ok(run.status === "completed" && run.conclusion === "success",
    workflow + " run " + run.id + " attempt " + run.run_attempt + ": " + (run.conclusion || run.status));
  return run;
}

export async function verifyCI(sha, repo, api = github) {
  const run = await trustedRun("ci.yml", sha, repo, api);
  const { jobs, total_count: count } = await api("runs/" + run.id + "/attempts/" + run.run_attempt + "/jobs?per_page=100");
  assert.equal(count, jobs.length);
  for (const name of requiredJobs) {
    const found = jobs.filter(j => j.name === name);
    assert.equal(found.length, 1, "Expected one job in the latest attempt: " + name);
    const [job] = found;
    assert.equal(job.run_id, run.id);
    assert.equal(job.run_attempt, run.run_attempt);
    assert.equal(job.head_sha, sha);
    assert.ok(job.status === "completed" && job.conclusion === "success", name + " did not pass");
  }
  return run;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { GITHUB_REF: ref, GITHUB_SHA: source, GITHUB_REPOSITORY: repo, PUBLISH: flag } = process.env;
  assert.match(flag, /^(true|false)$/);
  const commit = rev => execFileSync("git", ["rev-parse", "--verify", rev + "^{commit}"], { encoding: "utf8" }).trim();
  const sha = commit("HEAD");
  assert.equal(sha, commit(source));
  releaseRef({
    ref, version: workspaceVersion(), publish: flag === "true",
    notes: ["zh-cn", "en"].map(lang => readFileSync("release/notes/" + lang + ".md", "utf8")),
  });
  const run = await verifyCI(sha, repo);
  console.log("Verified", sha, "against", run.html_url, "attempt", run.run_attempt);
}
