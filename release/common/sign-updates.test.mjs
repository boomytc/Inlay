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
