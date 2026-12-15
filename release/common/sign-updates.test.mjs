import { test } from "node:test";
import assert from "node:assert/strict";
import { randomBytes, verify } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { collectReleaseAssets, releaseAssets } from "./collect-assets.mjs";
import { signUpdates } from "./sign-updates.mjs";
import { publicKey, signingKey, verificationKey, verifyFeed } from "./update-signing.mjs";
import { buildUploadPlan } from "../infra/publish-r2.mjs";

test("Debian sidecar is required, verified, and staged before the AppImage feed", (t) => {
  const bundle = mkdtempSync(join(tmpdir(), "inlay-deb-"));
  t.after(() => rmSync(bundle, { recursive: true }));
  const platform = "linux-x64", version = "0.0.042", out = join(bundle, "staged");
  const specs = releaseAssets(platform, version);
  const key = signingKey({ INLAY_UPDATE_PRIVATE_KEY: randomBytes(32).toString("base64") });
  const publicEd = verificationKey(publicKey(key));
  for (const { directory, name, update, detached } of specs) {
    if (!update && !detached) continue;
    mkdirSync(join(bundle, directory));
    writeFileSync(join(bundle, directory, name), randomBytes(127));
  }
  const feed = signUpdates({ platform, version, bundle, key });
  assert.equal(verifyFeed(feed, publicEd), true);
  assert.equal(feed.includes(".deb"), false);
  assert.equal(feed.includes(".AppImage"), true);
  const name = specs.find((asset) => asset.detached).name;
  const signature = join(bundle, "deb", name + ".sig");
  const bytes = readFileSync(join(bundle, "deb", name));
  const sig = readFileSync(signature);
  assert.equal(sig.length, 64);
  assert.equal(verify(null, bytes, publicEd, sig), true);
  bytes[0] ^= 1;
  assert.equal(verify(null, bytes, publicEd, sig), false);
  collectReleaseAssets({ platform, version, bundle, out });
  const plan = buildUploadPlan({ product: "inlay", channel: "stable", dir: out });
  assert.deepEqual(plan.phase2.map((x) => x.key), ["inlay/stable/appcast-linux.xml"]);
  assert.equal(plan.phase1.length, 3);
  assert.ok(plan.phase1.some(({ key }) => key === "inlay/stable/" + name + ".sig"));
  rmSync(signature);
  assert.throws(() => collectReleaseAssets({ platform, version, bundle, out: join(bundle, "other") }), /deb\.sig/);
});

test("public update checks reject stale feeds, partial GETs and corrupted downloads", async t => {
  const { verifyPlatform } = await import("../infra/verify-publication.mjs");
  const bundle = mkdtempSync(join(tmpdir(), "inlay-publish-"));
  t.after(() => rmSync(bundle, { recursive: true }));
  const platform = "windows-x64", version = "0.0.049-beta.1";
  const base = "https://example.test/inlay/beta";
  const key = signingKey({ INLAY_UPDATE_PRIVATE_KEY: randomBytes(32).toString("base64") });
  const publicEd = verificationKey(publicKey(key));
  const asset = releaseAssets(platform, version).find(a => a.update);
  mkdirSync(join(bundle, asset.directory));
  const bytes = randomBytes(127);
  writeFileSync(join(bundle, asset.directory, asset.name), bytes);
  const feed = signUpdates({ platform, version, bundle, key, base });
  const check = (fault, expected = version) => verifyPlatform(platform, expected, {
    base, key: publicEd, request: async (url, { headers }) => {
      if (url.endsWith(".xml")) {
        return new Response(fault === "feed" ? feed.replace("<!--", "extra<!--") : feed);
      }
      assert.equal(url, base + "/" + asset.name);
      if (headers?.Range) {
        assert.equal(headers.Range, "bytes=0-0");
        return new Response(bytes.subarray(0, 1), {
          status: fault === "range" ? 200 : 206, headers: { "Content-Range": "bytes 0-0/127" },
        });
      }
      return new Response(fault === "payload" ? Buffer.alloc(127) : bytes, {
        status: fault === "get" ? 206 : 200,
      });
    },
  });
  await check();
  await assert.rejects(check("feed"), /feed signature/);
  await assert.rejects(check("get"), /GET returned 206/);
  await assert.rejects(check("range"), /Range returned 200/);
  await assert.rejects(check("payload"), /invalid signature/);
  await assert.rejects(check(null, "0.0.050"), /0.0.050/);
});

test("public notes require complete bilingual files and a matching first byte range", async () => {
  const { verifyNotes } = await import("../infra/verify-publication.mjs");
  const check = async (channel, fault) => {
    const root = "https://example.test/custom/inlay";
    const seen = [];
    await verifyNotes({
      base: root + "/" + channel,
      request: async (url, { headers }) => {
        const file = url.split("/").pop();
        assert.equal(url, root + "/notes/" + file);
        const bytes = readFileSync(new URL("../notes/" + file, import.meta.url));
        const error = file === "en.md" && fault;
        if (headers?.Range) {
          assert.equal(headers.Range, "bytes=0-0");
          seen.push(file);
          return new Response(error === "byte" ? Buffer.from([0]) : bytes.subarray(0, 1), {
            status: error === "range" ? 200 : 206,
            headers: { "Content-Range": "bytes 0-0/" + bytes.length },
          });
        }
        return new Response(error === "stale" ? bytes.subarray(1) : bytes, {
          status: error === "partial" ? 206 : 200,
          headers: error === "header" ? { "Content-Range": "bytes 0-0/1" } : {},
        });
      },
    });
    assert.deepEqual(seen.sort(), ["en.md", "zh-cn.md"]);
  };
  await check("stable");
  await check("beta");
  await assert.rejects(check("stable", "partial"), /GET returned 206/);
  await assert.rejects(check("stable", "header"), /unexpected Content-Range/);
  await assert.rejects(check("stable", "stale"), /differs from release notes/);
  await assert.rejects(check("stable", "range"), /Range returned 200/);
  await assert.rejects(check("stable", "byte"), /wrong first byte/);
});

test("a rehearsal verifies all packages, signed feeds and embedded servers without the network", async t => {
  const { releasePlatforms } = await import("./collect-assets.mjs");
  const { manifest, serverAsset, serverSystems } = await import("./servers.mjs");
  const { verifyStaged } = await import("../infra/verify-publication.mjs");
  const bundle = mkdtempSync(join(tmpdir(), "inlay-rehearsal-"));
  t.after(() => rmSync(bundle, { recursive: true }));
  const dir = join(bundle, "out"), version = "0.0.055";
  const key = signingKey({ INLAY_UPDATE_PRIVATE_KEY: randomBytes(32).toString("base64") });
  for (const platform of releasePlatforms) {
    const platformDir = join(bundle, platform);
    for (const { directory, name, update, detached } of releaseAssets(platform, version)) {
      if (!update && !detached) continue;
      mkdirSync(join(platformDir, directory), { recursive: true });
      writeFileSync(join(platformDir, directory, name), randomBytes(127));
    }
    signUpdates({ platform, version, bundle: platformDir, key });
    collectReleaseAssets({ platform, version, bundle: platformDir, out: dir });
  }
  for (const system of serverSystems) writeFileSync(join(dir, serverAsset(version, system)), randomBytes(37));
  const embedded = manifest(dir, version);
  const check = () => verifyStaged(dir, version, embedded, { key: verificationKey(publicKey(key)) });
  await check();
  writeFileSync(join(dir, "unexpected"), "!");
  await assert.rejects(check(), /asset set/);
  rmSync(join(dir, "unexpected"));
  const app = releaseAssets("macos-arm64", version).find(a => a.update);
  writeFileSync(join(dir, app.name), randomBytes(127));
  await assert.rejects(check(), /invalid signature/);
  writeFileSync(join(dir, serverAsset(version, serverSystems[0])), randomBytes(37));
  await assert.rejects(check(), /client manifest/);
});
