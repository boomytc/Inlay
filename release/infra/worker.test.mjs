import assert from "node:assert/strict";
import test from "node:test";
import { releaseAssets, releasePlatforms } from "../common/collect-assets.mjs";
import worker from "./worker.js";

const origin = "https://example.com";
const assets = releasePlatforms.flatMap(platform =>
  releaseAssets(platform, "0.0.047").map(asset => asset.name));

// R2 can report the entire span in object.range even on a complete read.
async function read(path, { method = "GET", headers, prefix, missing = false } = {}) {
  const request = new Request("https://dl.example.com/" + path, { method, headers: { origin, ...headers } });
  let lookup;
  const response = await worker.fetch(request, {
    DOMAIN_PREFIX_MAP: prefix && JSON.stringify({ "dl.example.com": prefix }),
    RELEASES: {
      async get(key, options) {
        lookup = { key, options };
        if (missing) return null;
        const object = { size: 4, httpEtag: '"tag"', writeHttpMetadata(h) { h.set("cache-control", "no-cache"); } };
        if (options.onlyIf.get("if-none-match") === object.httpEtag) return object;
        const partial = options.range?.get("range") === "bytes=1-2";
        return {
          ...object,
          body: partial ? "bc" : "abcd",
          range: partial ? { offset: 1, length: 2 } : { offset: 0, length: 4 },
        };
      },
    },
  });
  return { response, lookup, request };
}

test("full Inlay downloads are 200 for every release asset and channel", async () => {
  for (const channel of ["stable", "beta"]) for (const file of assets) {
    for (const method of ["GET", "HEAD"]) {
      const key = `inlay/${channel}/${file}`;
      const { response, lookup } = await read(key + "?v=1", { method });
      assert.equal(response.status, 200, key);
      assert.equal(lookup.key, key);
      assert.ok(!("range" in lookup.options));
      assert.equal(response.headers.get("content-range"), null);
      assert.equal(response.headers.get("content-length"), "4");
      assert.equal(response.headers.get("accept-ranges"), "bytes");
      assert.equal(response.headers.get("access-control-allow-origin"), origin);
      assert.equal(response.headers.get("cache-control"), "no-cache");
      assert.equal(await response.text(), method === "GET" ? "abcd" : "");
    }
  }
});

const notes = ["inlay/notes/zh-cn.md", "inlay/notes/en.md"];

test("Inlay notes use full reads for GET and HEAD, including HEAD with Range", async () => {
  for (const key of notes) {
    for (const options of [{}, { method: "HEAD" }, { method: "HEAD", headers: { range: "bytes=1-2" } }]) {
      const { response, lookup, request } = await read(key + "?v=1", options);
      assert.equal(response.status, 200, key);
      assert.equal(lookup.key, key);
      assert.deepEqual(lookup.options, { onlyIf: request.headers });
      assert.equal(response.headers.get("content-range"), null);
      assert.equal(response.headers.get("content-length"), "4");
      assert.equal(response.headers.get("access-control-allow-origin"), origin);
      assert.equal(response.headers.get("cache-control"), "no-cache");
      assert.equal(await response.text(), options.method === "HEAD" ? "" : "abcd");
    }
    const path = key.replace("inlay/", "releases/");
    const mapped = await read(path, { prefix: "/inlay/" });
    assert.equal(mapped.lookup.key, key);
    assert.equal(mapped.response.status, 200);
    const cached = await read(key, { headers: { "if-none-match": '"tag"' } });
    assert.equal(cached.response.status, 304);
    assert.equal(cached.response.body, null);
    assert.equal((await read(key, { missing: true })).response.status, 404);
  }
});

test("explicit ranges including the complete span still get 206", async () => {
  const keys = [...assets.map(file => "inlay/stable/" + file), ...notes];
  for (const key of keys) for (const range of ["bytes=1-2", "bytes=0-3"]) {
    const { response, request, lookup } = await read(key, { headers: { range } });
    assert.equal(lookup.options.range, request.headers);
    assert.equal(response.status, 206);
    assert.equal(response.headers.get("content-range"), range.replace("=", " ") + "/4");
    assert.equal(await response.text(), range === "bytes=1-2" ? "bc" : "abcd");
  }
});

test("use the resolved bucket key and preserve conditional requests", async () => {
  const path = "releases/stable/appcast-macos-arm64.xml";
  const { lookup, response } = await read(path, { prefix: "/inlay/" });
  assert.equal(lookup.key, "inlay/stable/appcast-macos-arm64.xml");
  assert.equal(response.status, 200);
  const cached = await read(path, { prefix: "inlay", headers: { "if-none-match": '"tag"' } });
  assert.equal(cached.response.status, 304);
  assert.equal(cached.response.headers.get("etag"), '"tag"');
  assert.equal(cached.response.body, null);
  assert.equal((await read(path, { prefix: "inlay", missing: true })).response.status, 404);
});

test("other products and unrelated Inlay paths retain their R2 contract", async () => {
  const unrelated = assets.flatMap(file => [
    ["another/stable/" + file], ["inlay-pro/stable/" + file], ["releases/stable/" + file, "another"],
    ["inlay/archive/" + file], ["inlay/stable-preview/" + file], ["inlay/beta2/" + file],
    ["inlay/stable/" + file, "another"],
  ]);
  unrelated.push(
    ["another/notes/en.md"], ["inlay-pro/notes/zh-cn.md"], ["shared/notes/en.md"],
    ["inlay/notes/fr.md"], ["inlay/notes/en.md.old"], ["inlay/notes/archive/zh-cn.md"],
    ["releases/notes/en.md", "another"], ["inlay/notes/zh-cn.md", "another"],
  );
  for (const [path, prefix] of unrelated) {
    const { response, request, lookup } = await read(path, { prefix });
    assert.equal(lookup.key, prefix ? prefix + "/" + path.replace(/^releases\//, "") : path);
    assert.deepEqual(lookup.options, { onlyIf: request.headers, range: request.headers });
    assert.equal(response.status, 206);
    assert.equal(response.headers.get("content-range"), "bytes 0-3/4");
  }
});

test("CORS preflight does not access the bucket", async () => {
  const { response, lookup } = await read("inlay/stable/appcast-macos-arm64.xml", { method: "OPTIONS" });
  assert.equal(lookup, undefined);
  assert.equal(response.status, 204);
  assert.equal(response.headers.get("access-control-allow-origin"), origin);
  assert.match(response.headers.get("access-control-allow-headers"), /Range/);
});
