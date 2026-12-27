import assert from "node:assert/strict";
import { calendarVersion, nextVersion } from "./version.mjs";

export const noteFiles = ["release/notes/zh-cn.md", "release/notes/en.md"];
export const draft = "## Unreleased";

export function checkNotes(texts, current, { allowDraft = false } = {}) {
  assert.equal(texts.length, noteFiles.length);
  const headers = texts.map(text => {
    const lines = text.trim().split(/\r?\n/).filter(line => /^##\s/.test(line));
    assert.ok(lines.length && text.trimStart().startsWith(lines[0]), "Missing release notes header");
    return lines;
  });
  assert.deepEqual(headers[0], headers[1], "Release translations must cover identical versions and dates");
  const pending = headers[0][0] === draft;
  assert.ok(!pending || allowDraft, "Prepare the release notes before packaging");
  const versions = headers[0].slice(pending ? 1 : 0).map(line => {
    const version = line.split(" ")[1];
    const { date } = calendarVersion(version);
    assert.equal(line, `## ${version} · ${date}`, "Invalid release heading: " + line);
    return version;
  });
  for (const [i, version] of versions.entries()) {
    assert.equal(version, nextVersion(versions[i + 1], calendarVersion(version).date),
      "Skipped, duplicated or unordered release: " + version);
  }
  if (current) assert.equal(versions[0], current, "Latest notes differ from VERSION");
  return { pending, versions };
}
