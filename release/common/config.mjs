// Release build inputs: update channel and public key, signing thumbprint, and numeric version.
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { publicKey, signingKey } from "./update-signing.mjs";
import { workspaceVersion } from "./version.mjs";

export const version = () => workspaceVersion();
const identifier = readFileSync(new URL("./bundle-id", import.meta.url), "utf8").trim();

export function numericVersion(version) {
  const match = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/.exec(version);
  if (!match) throw new Error(`not a semantic version: ${version}`);
  const [major, minor, patch] = match.slice(1, 4).map(Number);
  if (major > 255 || minor > 255 || patch > 65535) throw new Error(`${version} exceeds Windows version limits (255.255.65535)`);
  const core = `${major}.${minor}.${patch}`;
  if (!match[4]) return core;
  const numbers = match[4].split(".").filter((part) => /^\d+$/.test(part));
  const revision = numbers.length ? Number(numbers.at(-1)) : 0;
  if (revision > 65535) throw new Error(`${version}: prerelease number exceeds 65535`);
  return `${core}.${revision}`;
}

// The update channels served by dl.amazingboom.app/inlay (or INLAY_UPDATE_BASE_URL) plus optional
// INLAY_UPDATE_MIRRORS. A prerelease version (with "-", such as 1.2.0-beta.1) goes to the beta channel.
const DEFAULT_UPDATE_BASE_URL = "https://dl.amazingboom.app/inlay";
const trimSlash = (url) => url.trim().replace(/\/+$/, "");
export const channelOf = (version) => version.includes("-") ? "beta" : "stable";
export const channelBase = (version, baseUrl = process.env.INLAY_UPDATE_BASE_URL || DEFAULT_UPDATE_BASE_URL) => {
  const root = trimSlash(baseUrl);
  if (!root) throw new Error("INLAY_UPDATE_BASE_URL must not be empty");
  return `${root}/${channelOf(version)}`;
};

function mirrorChannels(version, raw = process.env.INLAY_UPDATE_MIRRORS ?? "") {
  const channel = channelOf(version);
  const items = raw.split(/[\s,]+/).map((s) => s.trim()).filter(Boolean);
  const seen = new Set();
  const pairs = [];
  items.forEach((item, idx) => {
    const eq = item.indexOf("=");
    const [name, base] = eq > 0 ? [item.slice(0, eq).trim(), item.slice(eq + 1)] : [`mirror${idx === 0 ? "" : idx + 1}`, item];
    const url = `${trimSlash(base)}/${channel}`;
    if (!name || !trimSlash(base) || seen.has(url)) return;
    seen.add(url);
    pairs.push(`${name}=${url}`);
  });
  return pairs;
}

function resolveUpdateChannels(version, env = process.env) {
  const explicit = env.INLAY_UPDATE_CHANNELS?.trim();
  if (explicit) return explicit;
  const primaryUrl = channelBase(version, env.INLAY_UPDATE_BASE_URL || DEFAULT_UPDATE_BASE_URL);
  const primary = `${channelOf(version)}=${primaryUrl}`;
  const mirrors = mirrorChannels(version, env.INLAY_UPDATE_MIRRORS ?? "")
    .filter((entry) => entry.slice(entry.indexOf("=") + 1) !== primaryUrl);
  return [primary, ...mirrors].join(" ");
}

function releaseConfig({ version, thumbprint, key }) {
  if (thumbprint && !/^[0-9A-Fa-f]{40}$/.test(thumbprint)) throw new Error("--thumbprint must be a 40-digit SHA-1 certificate thumbprint");
  return {
    version, channel: channelOf(version), productName: "inlay", identifier,
    numericVersion: numericVersion(version), certificateThumbprint: thumbprint?.toUpperCase() ?? "",
    updateChannels: resolveUpdateChannels(version), updatePublicKey: publicKey(key),
  };
}

function main() {
  const args = process.argv.slice(2);
  const value = (flag) => args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined;
  const config = releaseConfig({ version: version(), thumbprint: value("--thumbprint"), key: signingKey() });
  if (value("--output")) writeFileSync(value("--output"), `${JSON.stringify(config)}\n`);
  else process.stdout.write(`${JSON.stringify(config)}\n`);
  if (process.env.GITHUB_ENV) {
    appendFileSync(process.env.GITHUB_ENV,
      `INLAY_UPDATE_CHANNELS=${config.updateChannels}\nINLAY_UPDATE_PUBLIC_KEY=${config.updatePublicKey}\n`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try { main(); } catch (error) { console.error(error.message); process.exitCode = 1; }
}
