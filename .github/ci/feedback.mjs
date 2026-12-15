// Local incremental feedback. One Cargo command at a time, one pending save
// regardless of burst size. Never replace the workspace CI with this command.
import { spawn } from "node:child_process";
import { watch } from "node:fs";
import { pathToFileURL } from "node:url";
import { root } from "../../release/common/version.mjs";

export function commands(options) {
  const args = [...options];
  const outline = args[0] === "--outline";
  const [name, filter] = outline
    ? ["inlay-app", "app::snapshot::workspace::outline_state_machine::"]
    : [args[0] ?? "inlay-app", args[1]];
  if (args.length > (outline ? 1 : 2) || !/^[\w-]+$/.test(name) || name.startsWith("-") || filter?.startsWith("-")) {
    throw new Error("Usage: node .github/ci/feedback.mjs [--watch] [--outline | PACKAGE [TEST_FILTER]]");
  }
  const steps = [["check", "--locked", "-p", name, "--tests"]];
  if (filter) steps.push(["test", "--locked", "-p", name, ...(outline ? ["--lib"] : []), filter]);
  return steps;
}

export function latest(steps, run, report) {
  let busy = false, pending = false;
  return async function enqueue() {
    pending = true;
    if (busy) return;
    busy = true;
    try {
      while (pending) {
        pending = false;
        for (const step of steps) {
          const start = performance.now();
          const status = await run(step);
          if (pending) break;
          report(step[0], status, performance.now() - start);
          if (status !== 0) break;
        }
      }
    } finally {
      busy = false;
    }
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.chdir(root);
  const args = process.argv.slice(2);
  const watching = args.includes("--watch");
  const steps = commands(args.filter(s => s !== "--watch"));
  const enqueue = latest(steps, step => new Promise(resolve => {
    const child = spawn("cargo", step, { stdio: "inherit" });
    child.once("error", error => { console.error(error.message); resolve(1); });
    child.once("close", code => resolve(code ?? 1));
  }), (name, status, ms) => {
    console.log("cargo %s %s %d ms", name, status === 0 ? "passed" : "failed", Math.round(ms));
    process.exitCode = status;
  });
  if (watching) {
    let timer;
    const save = () => {
      clearTimeout(timer);
      timer = setTimeout(enqueue, 120);
    };
    for (const dir of ["crates", "assets", "xtask", ".cargo"]) watch(dir, { recursive: true }, save);
    watch(".", (_, file) => {
      if (!file || ["Cargo.toml", "Cargo.lock", "VERSION", "rust-toolchain.toml", "clippy.toml"].includes(file)) save();
    });
  }
  await enqueue();
}
