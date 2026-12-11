// Generic two-phase atomic uploader for Cloudflare R2 (S3-compatible API, zero npm deps).
//
// Phase 1 uploads immutable versioned binaries (`Cache-Control: public, max-age=31536000, immutable`).
// Phase 2 uploads mutable indices such as `appcast-*.xml`, `notes/*.md`, and `notice.json`
// (`Cache-Control: public, max-age=300`) only after Phase 1 succeeds completely.
//
// Usage:
//   node release/infra/publish-r2.mjs --product <name> --channel <stable|beta> --dir <assets> [--notes <notes_dir>] [--dry-run]
//   node release/infra/publish-r2.mjs --prefix <r2_prefix> --dir <assets> [--immutable] [--dry-run]
//
// Required env (unless --dry-run):
//   R2_ENDPOINT          e.g. https://<account_id>.r2.cloudflarestorage.com
//   R2_ACCESS_KEY_ID
//   R2_SECRET_ACCESS_KEY
//   R2_BUCKET            (optional, defaults to "releases")

import { createHash, createHmac } from "node:crypto";
import { existsSync, openAsBlob, readdirSync, statSync } from "node:fs";
import { extname, join } from "node:path";
import { pathToFileURL } from "node:url";

const IMMUTABLE_CACHE = "public, max-age=31536000, immutable";
const MUTABLE_CACHE = "public, max-age=300";

const MIME_TYPES = {
  ".xml": "application/xml; charset=utf-8",
  ".md": "text/markdown; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".dmg": "application/x-apple-diskimage",
  ".appimage": "application/x-iso9660-appimage",
  ".deb": "application/vnd.debian.binary-package",
  ".rpm": "application/x-rpm",
  ".zst": "application/zstd",
  ".exe": "application/vnd.microsoft.portable-executable",
  ".msi": "application/x-msi",
  ".zip": "application/zip",
};

export function contentTypeFor(name) {
  const ext = extname(name).toLowerCase();
  return MIME_TYPES[ext] ?? "application/octet-stream";
}

export function isMutableIndex(name) {
  return /^appcast-.*\.xml$/i.test(name) || name === "notice.json" || /\.md$/i.test(name);
}

function listFiles(dir) {
  if (!existsSync(dir) || !statSync(dir).isDirectory()) {
    throw new Error(`directory does not exist: ${dir}`);
  }
  return readdirSync(dir, { withFileTypes: true })
    .filter((entry) => entry.isFile() && !entry.name.startsWith("."))
    .map((entry) => entry.name)
    .sort();
}

export function buildUploadPlan({ product, channel, prefix, dir, notes, immutable }) {
  const clean = (s) => s.replace(/^\/+|\/+$/g, "");
  let assetPrefix;
  let notesPrefix;
  if (prefix) {
    assetPrefix = clean(prefix);
    if (!assetPrefix) throw new Error("--prefix must not be empty");
  } else {
    if (!product || !channel) throw new Error("either --prefix or both --product and --channel are required");
    assetPrefix = `${clean(product)}/${clean(channel)}`;
    notesPrefix = `${clean(product)}/notes`;
  }

  const phase1 = [];
  const phase2 = [];
  for (const name of listFiles(dir)) {
    const item = {
      file: join(dir, name),
      key: `${assetPrefix}/${name}`,
      contentType: contentTypeFor(name),
    };
    if (!immutable && isMutableIndex(name)) {
      phase2.push({ ...item, cacheControl: MUTABLE_CACHE });
    } else {
      phase1.push({ ...item, cacheControl: IMMUTABLE_CACHE });
    }
  }

  if (notes) {
    if (!notesPrefix) throw new Error("--notes requires --product and --channel");
    for (const name of listFiles(notes)) {
      if (!name.endsWith(".md")) continue;
      phase2.push({
        file: join(notes, name),
        key: `${notesPrefix}/${name}`,
        contentType: contentTypeFor(name),
        cacheControl: MUTABLE_CACHE,
      });
    }
  }

  return { phase1, phase2 };
}

function hmac(key, data) {
  return createHmac("sha256", key).update(data).digest();
}

function encodeKey(key) {
  return key.split("/").map((seg) => encodeURIComponent(seg)).join("/");
}

async function putObject({ endpoint, bucket, accessKeyId, secretAccessKey }, item) {
  const now = new Date();
  const amzDate = now.toISOString().replace(/[:-]|\.\d{3}/g, "");
  const dateStamp = amzDate.slice(0, 8);
  const region = "auto";
  const service = "s3";

  const base = endpoint.replace(/\/+$/, "");
  const url = new URL(`${base}/${encodeURIComponent(bucket)}/${encodeKey(item.key)}`);
  const payloadHash = "UNSIGNED-PAYLOAD";

  const headers = {
    "cache-control": item.cacheControl,
    "content-type": item.contentType,
    host: url.host,
    "x-amz-content-sha256": payloadHash,
    "x-amz-date": amzDate,
  };
  const sortedNames = Object.keys(headers).sort();
  const canonicalHeaders = sortedNames.map((k) => `${k}:${headers[k]}\n`).join("");
  const signedHeaders = sortedNames.join(";");
  const canonicalRequest = [
    "PUT",
    url.pathname,
    "",
    canonicalHeaders,
    signedHeaders,
    payloadHash,
  ].join("\n");

  const requestDigest = createHash("sha256").update(canonicalRequest).digest("hex");
  const scope = `${dateStamp}/${region}/${service}/aws4_request`;
  const stringToSign = ["AWS4-HMAC-SHA256", amzDate, scope, requestDigest].join("\n");

  const kDate = hmac(`AWS4${secretAccessKey}`, dateStamp);
  const kRegion = hmac(kDate, region);
  const kService = hmac(kRegion, service);
  const kSigning = hmac(kService, "aws4_request");
  const signature = createHmac("sha256", kSigning).update(stringToSign).digest("hex");

  const authorization = `AWS4-HMAC-SHA256 Credential=${accessKeyId}/${scope}, SignedHeaders=${signedHeaders}, Signature=${signature}`;
  const body = await openAsBlob(item.file, { type: item.contentType });

  const response = await fetch(url, {
    method: "PUT",
    headers: {
      "Cache-Control": item.cacheControl,
      "Content-Type": item.contentType,
      "x-amz-content-sha256": payloadHash,
      "x-amz-date": amzDate,
      Authorization: authorization,
    },
    body,
    signal: AbortSignal.timeout(600_000),
  });
  if (!response.ok) {
    const detail = (await response.text().catch(() => "")).slice(0, 400);
    throw new Error(`R2 PUT ${item.key} failed (${response.status}): ${detail}`);
  }
}

async function main() {
  const args = process.argv.slice(2);
  const value = (flag) => args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined;
  const has = (flag) => args.includes(flag);

  const dir = value("--dir");
  if (!dir) throw new Error("missing --dir");

  const plan = buildUploadPlan({
    product: value("--product"),
    channel: value("--channel"),
    prefix: value("--prefix"),
    dir,
    notes: value("--notes"),
    immutable: has("--immutable"),
  });

  if (plan.phase1.length === 0 && plan.phase2.length === 0) {
    throw new Error(`no files found to upload in ${dir}`);
  }

  if (has("--dry-run")) {
    process.stdout.write(`${JSON.stringify(plan, null, 2)}\n`);
    return;
  }

  const endpoint = process.env.R2_ENDPOINT?.trim();
  const accessKeyId = process.env.R2_ACCESS_KEY_ID?.trim();
  const secretAccessKey = process.env.R2_SECRET_ACCESS_KEY?.trim();
  const bucket = process.env.R2_BUCKET?.trim() || "releases";
  if (!endpoint || !accessKeyId || !secretAccessKey) {
    throw new Error("R2_ENDPOINT, R2_ACCESS_KEY_ID, and R2_SECRET_ACCESS_KEY are required");
  }
  const cfg = { endpoint, bucket, accessKeyId, secretAccessKey };

  console.log(`Phase 1: uploading ${plan.phase1.length} immutable object(s) to r2://${bucket}/`);
  for (const item of plan.phase1) {
    console.log(`  PUT ${item.key} (${item.cacheControl})`);
    await putObject(cfg, item);
  }

  console.log(`Phase 2: uploading ${plan.phase2.length} mutable index object(s) to r2://${bucket}/`);
  for (const item of plan.phase2) {
    console.log(`  PUT ${item.key} (${item.cacheControl})`);
    await putObject(cfg, item);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
