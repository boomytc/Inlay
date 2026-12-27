// Only stable tags on origin consume a number. Unpushed tags and previous
// preparations (including yesterday's unfinished candidate) have no effect.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { checkNotes, draft, noteFiles } from "./notes.mjs";
import { calendarVersion, nextVersion, releaseDate, root } from "./version.mjs";

export function previousRelease(directory, source = "origin", exclude) {
  const git = (...args) => execFileSync("git", args, { cwd: directory, encoding: "utf8" }).trim();
  const refs = git("ls-remote", "--tags", "--refs", source, "refs/tags/v*");
  const releases = [];
  for (const line of refs.split("\n")) {
    const match = /^([a-f0-9]+)\s+refs\/tags\/v(\d{2}\.\d{4}\.\d+)$/.exec(line);
    if (!match || match[2] === exclude) continue;
    const [, oid, version] = match;
    calendarVersion(version);
    releases.push({ oid, version });
  }
  releases.sort((a, b) => b.version.localeCompare(a.version, "en", { numeric: true }));
  if (!releases.length) return undefined;
  const { oid, version } = releases[0];
  const ref = "refs/tags/v" + version;
  assert.equal(git("rev-parse", "--verify", ref), oid, "Sync and verify " + ref);
  assert.equal(git("show", ref + ":VERSION"), version, "Tagged VERSION differs from " + ref);
  git("merge-base", "--is-ancestor", ref, "HEAD");
  return version;
}

export function prepareVersion(directory = root, date = releaseDate()) {
  const previous = previousRelease(directory);
  const candidate = nextVersion(previous, date);
  const read = file => readFileSync(join(directory, file), "utf8");
  const current = read("VERSION").trim();
  const notes = noteFiles.map(read);
  const { pending, versions } = checkNotes(notes, current, { allowDraft: true });
  // Never rename the last published section or carry an abandoned candidate into history.
  assert.equal(versions[pending ? 0 : 1], previous,
    `Add ${draft} above ${previous ?? "the first release"} in both release notes`);
  const heading = `## ${candidate} · ${date}`;
  const updated = notes.map((text, i) => {
    assert.match(text.trimStart().split(/^## /m)[1], /^- \S/m, "Missing release entry in " + noteFiles[i]);
    return text.trimStart().replace(/^[^\r\n]+/, heading);
  });
  checkNotes(updated, candidate);
  // Finish validating both translations before writing any file.
  for (const [i, file] of [...noteFiles, "VERSION"].entries()) {
    const content = i === noteFiles.length ? candidate + "\n" : updated[i];
    if (read(file) !== content) writeFileSync(join(directory, file), content);
  }
  return candidate;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { console.log(prepareVersion()); } catch (error) { console.error(error.message); process.exitCode = 1; }
}
