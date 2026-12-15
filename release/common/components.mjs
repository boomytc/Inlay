// Sign the final packaged helper. A macOS code signature and AppImage's RPATH
// rewrite both change its bytes. Never sign a pre-packaging copy.
import { createHash, verify } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { publicKey, signBytes, signingKey, verificationKey } from "./update-signing.mjs";
import { workspaceVersion } from "./version.mjs";

const platforms = new Map([
  ["aarch64-apple-darwin", "Darwin-arm64"],
  ["x86_64-apple-darwin", "Darwin-x86_64"],
  ["x86_64-pc-windows-msvc", "Windows-x86_64"],
  ["x86_64-unknown-linux-gnu", "Linux-x86_64"],
  ["aarch64-unknown-linux-gnu", "Linux-aarch64"],
]);

// Keep the canonical signed message in sync with inlay-components/src/local.rs.
export function ptyMessage(target, version, bytes) {
  const system = platforms.get(target);
  if (!system || !bytes.length) throw new Error("Unsupported or empty terminal component");
  const digest = createHash("sha256").update(bytes).digest("hex");
  return Buffer.from(`inlay-component-v1\ninlay-pty\n${version}\n${system}\n${bytes.length}\n${digest}\n`);
}

export function signPty(target, version, binary, signature, env) {
  const key = signingKey(env);
  if (Buffer.from(publicKey(key), "base64").toString("hex") !== env.INLAY_COMPONENT_KEY_HEX) {
    throw new Error("Component signing key does not match the embedded public key");
  }
  const message = ptyMessage(target, version, readFileSync(binary));
  writeFileSync(signature, Buffer.from(signBytes(message, key), "base64"));
  verifyPty(target, version, binary, signature, env);
}

export function verifyPty(target, version, binary, signature, env) {
  const message = ptyMessage(target, version, readFileSync(binary));
  const key = verificationKey(Buffer.from(env.INLAY_COMPONENT_KEY_HEX, "hex").toString("base64"));
  if (!verify(null, message, key, readFileSync(signature))) throw new Error("Invalid terminal component signature");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const [mode, target, binary, signature] = process.argv.slice(2);
    if (!["sign", "verify"].includes(mode) || !signature) throw new Error("Expected sign|verify target binary signature");
    const run = mode === "sign" ? signPty : verifyPty;
    run(target, workspaceVersion(), binary, signature, process.env);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
