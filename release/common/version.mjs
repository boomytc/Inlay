// Reading VERSION for a build never allocates a release or contacts Git.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

export function releaseDate(now = new Date()) {
  return new Intl.DateTimeFormat("sv-SE", {
    timeZone: "Asia/Shanghai", year: "numeric", month: "2-digit", day: "2-digit",
  }).format(now);
}

export function calendarVersion(version) {
  const match = /^(\d{2})\.(\d{2})(\d{2})\.([1-9]\d*)$/.exec(version);
  assert.ok(match, "Expected YY.MMDD.R, got " + version);
  const [, year, month, day, revision] = match;
  const date = `20${year}-${month}-${day}`;
  const parsed = new Date(date);
  assert.ok(Number.isFinite(parsed.valueOf()) && parsed.toISOString().startsWith(date), "Invalid release date: " + date);
  assert.ok(Number(revision) <= 65535, "Release number exceeds the Windows version limit");
  return { date, revision: Number(revision) };
}

export function nextVersion(previous, date) {
  const last = previous ? calendarVersion(previous) : null;
  assert.ok(!last || last.date <= date, "Invalid previous release or date rollback: " + previous);
  const revision = last?.date === date ? last.revision + 1 : 1;
  const version = `${date.slice(2, 4)}.${date.slice(5, 7)}${date.slice(8)}.${revision}`;
  assert.equal(calendarVersion(version).date, date);
  return version;
}

export function workspaceVersion(directory = root) {
  const version = readFileSync(join(directory, "VERSION"), "utf8").trim();
  calendarVersion(version);
  return version;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { console.log(workspaceVersion()); } catch (error) { console.error(error.message); process.exitCode = 1; }
}
