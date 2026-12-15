// Never suppress a main push. Only audited PRs whose entire diff is on the
// allowlist may finish with the documentation checks alone.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { workspaceVersion } from "../../release/common/version.mjs";

const readmes = ["README.md", "README.en.md"];
const notes = ["release/notes/zh-cn.md", "release/notes/en.md"];
const docs = new Set([...readmes, ...notes]);

export function changes(event, payload, git = (...args) =>
  execFileSync("git", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] })) {
  try {
    const pr = event === "pull_request";
    if (!pr && (event !== "push" || payload.forced || payload.created || payload.deleted)) return [];
    const head = pr ? payload.pull_request.head.sha : payload.after;
    const base = pr ? payload.pull_request.base.sha : payload.before;
    for (const id of [base, head]) {
      if (!/^[0-9a-f]{40}$/.test(id) || /^0+$/.test(id)) return [];
    }
    const merge = git("merge-base", "--all", base, head).trim();
    if (!/^[0-9a-f]{40}$/.test(merge) || (!pr && merge !== base)) return [];
    return git("diff", "--no-renames", "--name-only", "-z", merge, head, "--").split("\0").filter(Boolean);
  } catch {
    return []; // Shallow checkout, missing base or ambiguous history.
  }
}

export function classify(paths, event, audited) {
  const docsOnly = paths.length > 0 && paths.every(path => docs.has(path));
  const approved = /^\d+$/.test(audited) && Number(audited) >= 20;
  return { docsOnly, light: event === "pull_request" && docsOnly && approved };
}

export function checkNotes(texts, current) {
  const headers = texts.map(text => {
    const lines = text.trim().split(/\r?\n/).filter(line => /^##\s/.test(line));
    assert.ok(lines.length && text.trimStart().startsWith(lines[0]), "Missing release notes header");
    const versions = lines.map(line => {
      const match = /^## (\d+\.\d+\.\d+)(?:-([\w.-]+))?(?:\+[\w.-]+)? · (\d{4}-\d\d-\d\d)$/.exec(line);
      assert.ok(match, "Invalid heading: " + line);
      const [, core, pre, date] = match;
      assert.equal(new Date(date).toISOString().slice(0, 10), date);
      return { core, pre, date };
    });
    const compare = (a, b) => a.localeCompare(b, "en", { numeric: true });
    for (const [i, item] of versions.entries()) {
      if (i === 0) continue;
      const prev = versions[i - 1];
      const order = compare(prev.core, item.core) || (prev.pre && item.pre
        ? compare(prev.pre, item.pre) : Number(!!item.pre) - Number(!!prev.pre));
      assert.ok(order > 0 && prev.date >= item.date, "Duplicate or unordered heading: " + lines[i]);
    }
    if (current) assert.equal(lines[0].split(" ")[1], current, "Latest notes differ from VERSION");
    return lines;
  });
  assert.deepEqual(headers[0], headers[1], "Release translations must cover identical versions and dates");
}

export function checkLinks(text, exists = existsSync) {
  const anchors = new Set([...text.matchAll(/^#+ (.+)$/gm)].map(m =>
    m[1].trim().toLowerCase().replace(/[^\p{L}\p{N}_ -]/gu, "").replaceAll(" ", "-")));
  const links = [...text.matchAll(/(?:href|src)=["']([^"']*)["']|\]\(([^)]*)\)/g)];
  assert.ok(links.length, "README contains no links");
  for (const [, html, markdown] of links) {
    const ref = html ?? markdown;
    assert.ok(ref && !/\s|^\/\//.test(ref), "Malformed link: " + ref);
    if (/^https?:\/\//i.test(ref)) {
      assert.ok(new URL(ref).hostname);
    } else if (ref.startsWith("#")) {
      assert.ok(anchors.has(decodeURIComponent(ref.slice(1))), "Missing heading: " + ref);
    } else {
      const path = decodeURIComponent(ref.split(/[?#]/)[0]);
      assert.ok(!/^\/|:|\\/.test(path) && !path.split("/").includes("..") && exists(path), "Broken link: " + ref);
    }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { GITHUB_EVENT_NAME: event, GITHUB_EVENT_PATH: payload, AUDITED_DOCS_PRS: audited } = process.env;
  const read = path => readFileSync(path, "utf8");
  const paths = payload ? changes(event, JSON.parse(read(payload))) : [];
  const { docsOnly, light } = classify(paths, event, audited);
  const report = "Changed paths: " + paths.length + ", docs only: " + docsOnly + ", light PR: " + light;
  console.log(report);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report + "\n");
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, "light=" + light + "\n");
  checkNotes(notes.map(read), docsOnly || !payload ? workspaceVersion() : undefined);
  for (const file of readmes) checkLinks(read(file));
}
