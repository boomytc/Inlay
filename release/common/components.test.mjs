import { test } from "node:test";
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { publicKey, signingKey } from "./update-signing.mjs";
import { ptyMessage, signPty, verifyPty } from "./components.mjs";

test("release helper signatures are bound to the target, build and final bytes", t => {
  const dir = mkdtempSync(join(tmpdir(), "inlay-components-"));
  t.after(() => rmSync(dir, { recursive: true }));
  const env = { INLAY_UPDATE_PRIVATE_KEY: randomBytes(32).toString("base64") };
  env.INLAY_COMPONENT_KEY_HEX = Buffer.from(publicKey(signingKey(env)), "base64").toString("hex");
  const bytes = Buffer.from("helper");
  const binary = join(dir, "inlay-pty"), signature = binary + ".sig", version = "0.1.012";
  const fixture = new URL("../../crates/inlay-components/tests/terminal-envelope.txt", import.meta.url);
  assert.deepEqual(ptyMessage("aarch64-apple-darwin", version, bytes), readFileSync(fixture));
  writeFileSync(binary, bytes);
  for (const target of ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]) {
    signPty(target, version, binary, signature, env);
    assert.equal(readFileSync(signature).length, 64);
    verifyPty(target, version, binary, signature, { INLAY_COMPONENT_KEY_HEX: env.INLAY_COMPONENT_KEY_HEX });
    assert.throws(() => verifyPty(target, "0.1.013", binary, signature, env), /Invalid/);
  }
  const target = "x86_64-unknown-linux-gnu";
  assert.throws(() => verifyPty("x86_64-apple-darwin", version, binary, signature, env), /Invalid/);
  writeFileSync(binary, Buffer.from("HELPER"));
  assert.throws(() => verifyPty(target, version, binary, signature, env), /Invalid/);
  assert.throws(() => signPty(target, version, binary, signature, { ...env, INLAY_COMPONENT_KEY_HEX: "" }), /does not match/);
  assert.throws(() => ptyMessage("unsupported", version, bytes), /Unsupported/);
});
