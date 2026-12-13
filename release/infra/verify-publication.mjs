// Check the same public URLs as the updater, without R2 credentials or cache-busting parameters.
import assert from "node:assert/strict";
import { verify } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { releaseAssets, releasePlatforms } from "../common/collect-assets.mjs";
import { channelBase, version } from "../common/config.mjs";
import { verifyFeed } from "../common/update-signing.mjs";

const publishedKey = readFileSync(new URL("../common/update-public.pem", import.meta.url));

export async function verifyPlatform(platform, expected, {
  dir, base = channelBase(expected), key = publishedKey, request = fetch,
} = {}) {
  const assets = releaseAssets(platform, expected);
  const url = name => base + "/" + encodeURIComponent(name);
  async function download(name) {
    const res = await request(url(name), { signal: AbortSignal.timeout(120_000) });
    assert.equal(res.status, 200, name + " GET returned " + res.status);
    assert.equal(res.headers.get("content-range"), null, name + " unexpected Content-Range");
    const bytes = Buffer.from(await res.arrayBuffer());
    assert.ok(bytes.length, name + " empty response");
    if (dir) assert.ok(bytes.equals(readFileSync(join(dir, name))), name + " differs from staged artifact");
    return bytes;
  }
  async function payload(name, signature) {
    const bytes = await download(name);
    assert.ok(verify(null, bytes, key, signature), name + " invalid signature");
    const res = await request(url(name), {
      headers: { Range: "bytes=0-0" }, signal: AbortSignal.timeout(30_000),
    });
    assert.equal(res.status, 206, name + " Range returned " + res.status);
    assert.equal(res.headers.get("content-range"), "bytes 0-0/" + bytes.length);
    assert.deepEqual(Buffer.from(await res.arrayBuffer()), bytes.subarray(0, 1));
    return bytes.length;
  }
  const feed = await download(assets.find(a => a.feed).name);
  assert.ok(verifyFeed(feed, key), platform + " invalid feed signature");
  const xml = feed.toString("utf8");
  assert.equal(/<sparkle:version>([^<]+)<\/sparkle:version>/.exec(xml)?.[1], expected);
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
    await payload(name, await download(name + ".sig"));
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  for (const platform of releasePlatforms) {
    // Mutable feeds can still be cached for five minutes after a release.
    for (const backoff of [10, 30, 60, 90, 120, 0]) {
      try {
        await verifyPlatform(platform, version(), { dir: process.argv[2] });
        console.log(platform, version(), "verified");
        break;
      } catch (error) {
        if (!backoff) throw error;
        console.warn(platform, error.message, "retry in", backoff, "seconds");
        await delay(backoff * 1000);
      }
    }
  }
}
