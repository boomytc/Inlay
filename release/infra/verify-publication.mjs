// Check the same public URLs as the updater, without R2 credentials or cache-busting parameters.
import assert from "node:assert/strict";
import { verify } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { releaseAssets, releasePlatforms } from "../common/collect-assets.mjs";
import { channelBase, version } from "../common/config.mjs";
import { manifest, serverAsset, serverSystems } from "../common/servers.mjs";
import { verifyFeed } from "../common/update-signing.mjs";

const publishedKey = readFileSync(new URL("../common/update-public.pem", import.meta.url));

async function download(url, request) {
  const res = await request(url, { signal: AbortSignal.timeout(120_000) });
  assert.equal(res.status, 200, url + " GET returned " + res.status);
  assert.equal(res.headers.get("content-range"), null, url + " unexpected Content-Range");
  const bytes = Buffer.from(await res.arrayBuffer());
  assert.ok(bytes.length, url + " empty response");
  return bytes;
}

async function verifyRange(url, bytes, request) {
  const res = await request(url, {
    headers: { Range: "bytes=0-0" }, signal: AbortSignal.timeout(30_000),
  });
  assert.equal(res.status, 206, url + " Range returned " + res.status);
  assert.equal(res.headers.get("content-range"), "bytes 0-0/" + bytes.length, url + " invalid range");
  assert.deepEqual(Buffer.from(await res.arrayBuffer()), bytes.subarray(0, 1), url + " wrong first byte");
}

export async function verifyNotes({ base = channelBase(), request = fetch } = {}) {
  for (const file of ["zh-cn.md", "en.md"]) {
    const url = new URL("../notes/" + file, base + "/").href;
    const bytes = await download(url, request);
    const expected = readFileSync(new URL("../notes/" + file, import.meta.url));
    assert.ok(bytes.equals(expected), url + " differs from release notes");
    await verifyRange(url, bytes, request);
  }
}

export async function verifyPlatform(platform, expected, {
  dir, base = channelBase(), key = publishedKey, request = fetch, local = false,
} = {}) {
  const assets = releaseAssets(platform, expected);
  const url = name => base + "/" + encodeURIComponent(name);
  async function asset(name) {
    if (local) return readFileSync(join(dir, name));
    const bytes = await download(url(name), request);
    if (dir) assert.ok(bytes.equals(readFileSync(join(dir, name))), name + " differs from staged artifact");
    return bytes;
  }
  async function payload(name, signature) {
    const bytes = await asset(name);
    assert.ok(verify(null, bytes, key, signature), name + " invalid signature");
    if (!local) await verifyRange(url(name), bytes, request);
    return bytes.length;
  }
  const feed = await asset(assets.find(a => a.feed).name);
  assert.ok(verifyFeed(feed, key), platform + " invalid feed signature");
  const xml = feed.toString("utf8");
  assert.equal(/<sparkle:version>([^<]+)<\/sparkle:version>/.exec(xml)?.[1], expected);
  assert.equal(/<sparkle:shortVersionString>([^<]+)<\/sparkle:shortVersionString>/.exec(xml)?.[1], expected);
  const enclosures = xml.match(/<enclosure\s[^>]+>/g) ?? [];
  assert.equal(enclosures.length, 1);
  const attrs = Object.fromEntries([...enclosures[0].matchAll(/([\w:]+)="([^"]*)"/g)].map(m => [m[1], m[2]]));
  const update = assets.find(a => a.update);
  assert.equal(attrs.url, url(update.name));
  assert.equal(attrs["sparkle:os"], platform.split("-")[0]);
  assert.equal(attrs.arch, platform.endsWith("arm64") ? "arm64" : "x86_64");
  if (platform.startsWith("windows")) assert.equal(attrs.installer, update.directory);
  const size = await payload(update.name, Buffer.from(attrs["sparkle:edSignature"], "base64"));
  assert.equal(Number(attrs.length), size);
  for (const { name } of assets.filter(a => a.detached)) {
    await payload(name, await asset(name + ".sig"));
  }
}

export async function verifyStaged(dir, expected, embedded, options = {}) {
  const names = releasePlatforms.flatMap(p => releaseAssets(p, expected).map(a => a.name));
  names.push(...serverSystems.map(system => serverAsset(expected, system)));
  assert.deepEqual(readdirSync(dir).sort(), names.sort(), "Unexpected release asset set");
  assert.equal(manifest(dir, expected), embedded, "Staged servers differ from client manifest");
  for (const platform of releasePlatforms) {
    await verifyPlatform(platform, expected, { ...options, dir, local: true });
    console.log(platform, expected, "verified locally");
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv[2] === "--staged") {
    await verifyStaged(process.argv[3], version(), process.env.INLAY_REMOTE_SERVERS);
  } else {
    await verifyPublished(process.argv[2]);
  }
}

async function verifyPublished(dir) {
  const checks = releasePlatforms.map(platform => [
    platform, () => verifyPlatform(platform, version(), { dir }),
  ]);
  checks.push(["notes", () => verifyNotes()]);
  for (const [label, check] of checks) {
    // Mutable feeds and notes can still be cached for five minutes after a release.
    for (const backoff of [10, 30, 60, 90, 120, 0]) {
      try {
        await check();
        console.log(label, version(), "verified");
        break;
      } catch (error) {
        if (!backoff) throw error;
        console.warn(label, error.message, "retry in", backoff, "seconds");
        await delay(backoff * 1000);
      }
    }
  }
}
