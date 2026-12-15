import assert from "node:assert/strict";
import { test } from "node:test";
import { commands, latest } from "./feedback.mjs";

test("only the newest save proceeds to module tests, and failures propagate", async () => {
  const steps = commands(["--outline"]);
  assert.deepEqual(commands([]), [steps[0]]);
  assert.ok(steps[1].at(-1).endsWith("outline_state_machine::"));
  assert.equal(commands(["inlay-editor", "tools::latex::"])[1].at(-1), "tools::latex::");
  assert.throws(() => commands(["--bad"]));
  const ran = [], reported = [];
  let unblock;
  const first = new Promise(resolve => { unblock = resolve; });
  const enqueue = latest(steps, async ([name]) => {
    ran.push(name);
    return ran.length === 1 ? first : name === "test" ? 7 : 0;
  }, (name, code) => reported.push([name, code]));
  const running = enqueue();
  await Promise.all([enqueue(), enqueue(), enqueue()]);
  unblock(1);
  await running;
  assert.deepEqual(ran, ["check", "check", "test"]);
  assert.deepEqual(reported, [["check", 0], ["test", 7]]);
  const fail = latest(steps, async () => 10, (name, code) => reported.push([name, code]));
  await fail();
  assert.deepEqual(reported.at(-1), ["check", 10]);
});
