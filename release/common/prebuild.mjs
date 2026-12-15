// A prebuild is a candidate, never a requirement. Only accept one immutable
// artifact from the latest successful attempt of this commit's main push.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFileSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { github, trustedRun } from "./ci.mjs";
import { manifest, serverSystems } from "./servers.mjs";

const receipt = "provenance.json";
const workflow = "servers.yml";
const binaries = serverSystems.map(system => "inlay-server-" + system);

function checkFiles(dir, names) {
  const files = readdirSync(dir, { withFileTypes: true });
  assert.ok(files.every(f => f.isFile()), "Only regular server files are allowed");
  assert.deepEqual(files.map(f => f.name).sort(), names.toSorted(), "Unexpected remote server set");
  return manifest(dir);
}

export function record(dir, source) {
  const digest = checkFiles(dir, binaries);
  writeFileSync(join(dir, receipt), JSON.stringify({ ...source, manifest: digest }), { flag: "wx" });
}

export function validate(dir, source) {
  const digest = checkFiles(dir, [...binaries, receipt]);
  const recorded = JSON.parse(readFileSync(join(dir, receipt), "utf8"));
  assert.deepEqual(recorded, { ...source, manifest: digest }, "Server provenance or SHA-256 mismatch");
  return digest;
}

export async function lookup(sha, repo, api = github) {
  const run = await trustedRun(workflow, sha, repo, api);
  const name = "inlay-servers-" + run.run_attempt;
  const found = await api("runs/" + run.id + "/artifacts?name=" + name + "&per_page=100");
  const [artifact] = found.artifacts;
  assert.equal(found.total_count, 1);
  assert.equal(found.artifacts.length, 1);
  assert.equal(artifact.name, name);
  assert.equal(artifact.expired, false);
  assert.ok(Number.isSafeInteger(artifact.id) && artifact.id > 0);
  assert.match(artifact.digest, /^sha256:[0-9a-f]{64}$/);
  const origin = artifact.workflow_run;
  assert.equal(origin.id, run.id);
  assert.equal(origin.head_sha, sha);
  assert.equal(origin.head_branch, "main");
  assert.ok(Number.isSafeInteger(run.repository.id));
  assert.equal(origin.repository_id, run.repository.id);
  assert.equal(origin.head_repository_id, run.repository.id);
  return { id: artifact.id, run: run.id, attempt: run.run_attempt };
}

export function compare(fresh, candidate, reused) {
  if (reused) assert.equal(fresh, candidate, "Server bytes changed after validation");
  if (!candidate) return "Built all servers from source";
  const known = new Set(candidate.split(" "));
  const diff = fresh.split(" ").filter(item => !known.has(item)).map(item => item.split(":")[0]);
  if (diff.length || fresh !== candidate) {
    return "::warning::Shadow comparison differs (" + diff.join(", ") + "). Using fresh builds.";
  }
  return reused ? "Reused all six verified servers" : "Shadow comparison matched all six servers";
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [command, dir] = process.argv.slice(2);
  const env = process.env;
  const repo = env.GITHUB_REPOSITORY;
  const sha = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
  const output = (key, value) => appendFileSync(env.GITHUB_OUTPUT, key + "=" + value + "\n");
  const source = (id, attempt) => ({ repo, sha, workflow, run: Number(id), attempt: Number(attempt) });
  if (command === "record") {
    assert.equal(env.GITHUB_EVENT_NAME, "push");
    assert.equal(env.GITHUB_REF, "refs/heads/main");
    record(dir, source(env.GITHUB_RUN_ID, env.GITHUB_RUN_ATTEMPT));
  } else if (command === "lookup" || command === "validate") {
    try {
      if (command === "lookup") {
        for (const [key, value] of Object.entries(await lookup(sha, repo))) output(key, value);
      } else {
        const result = validate(dir, source(env.SOURCE_RUN, env.SOURCE_ATTEMPT));
        output("manifest", result);
      }
    } catch (error) {
      console.warn("::warning::Rejected server candidate, rebuilding from source. " + error.message.split("\n")[0]);
    }
  } else if (command === "collect") {
    const result = checkFiles(dir, binaries);
    console.log(compare(result, env.CANDIDATE, env.REUSED === "true"));
    output("manifest", result);
  } else throw new Error("Unknown prebuild command");
}
