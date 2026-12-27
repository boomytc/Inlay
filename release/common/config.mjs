// Release build inputs: update channel and public key, signing thumbprint, and numeric version.
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { publicKey, signingKey } from "./update-signing.mjs";
import { calendarVersion, workspaceVersion } from "./version.mjs";

export const version = () => workspaceVersion();
const identifier = readFileSync(new URL("./bundle-id", import.meta.url), "utf8").trim();

export function numericVersion(version) {
  // NSIS VERSIONINFO uses four 16-bit fields. Keep MMDD as a single number.
  calendarVersion(version);
  return version.split(".").map(Number).join(".");
}

const DEFAULT_UPDATE_BASE_URL = "https://dl.amazingboom.app/inlay";
const trimSlash = (url) => url.trim().replace(/\/+$/, "");
const channel = "stable";
export const channelBase = (baseUrl = process.env.INLAY_UPDATE_BASE_URL || DEFAULT_UPDATE_BASE_URL) => {
  const root = trimSlash(baseUrl);
  if (!root) throw new Error("INLAY_UPDATE_BASE_URL must not be empty");
  return `${root}/${channel}`;
};

function mirrorChannels(raw = process.env.INLAY_UPDATE_MIRRORS ?? "") {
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

function resolveUpdateChannels(env = process.env) {
  const explicit = env.INLAY_UPDATE_CHANNELS?.trim();
  if (explicit) return explicit;
  const primaryUrl = channelBase(env.INLAY_UPDATE_BASE_URL || DEFAULT_UPDATE_BASE_URL);
  const primary = `${channel}=${primaryUrl}`;
  const mirrors = mirrorChannels(env.INLAY_UPDATE_MIRRORS ?? "")
    .filter((entry) => entry.slice(entry.indexOf("=") + 1) !== primaryUrl);
  return [primary, ...mirrors].join(" ");
}

function releaseConfig({ version, thumbprint, key }) {
  if (thumbprint && !/^[0-9A-Fa-f]{40}$/.test(thumbprint)) throw new Error("--thumbprint must be a 40-digit SHA-1 certificate thumbprint");
  return {
    version, channel, productName: "inlay", identifier,
    numericVersion: numericVersion(version), certificateThumbprint: thumbprint?.toUpperCase() ?? "",
    updateChannels: resolveUpdateChannels(), updatePublicKey: publicKey(key),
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
