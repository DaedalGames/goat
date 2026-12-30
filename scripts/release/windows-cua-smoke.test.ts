// What windows-cua-smoke.ts takes as proof of a started driver. The smoke itself needs an installed Windows app.
import * as NodeAssert from "node:assert/strict";
import * as NodeTest from "node:test";

import { engineSessionProblem, permissionCheckProblem } from "./windows-cua-smoke.ts";

NodeTest.test("the Windows driver smoke takes only an answer that a started driver gave", () => {
  const answer = (state: string) => ({ computerUsePermissions: { state, nextStep: "The computer use driver in GOAT 2 did not answer." } });
  NodeAssert.equal(permissionCheckProblem(answer("ready")), null);
  for (const value of [answer("driver_unavailable"), answer("helper_unreachable"), {}]) NodeAssert.ok(permissionCheckProblem(value));
  NodeAssert.equal(engineSessionProblem('{"ok":true,"result":{"apps":[]}}'), null);
  for (const stdout of ['{"ok":false,"error":{"code":"computer_use_unavailable"}}', '{"ok":true,"result":null}', ""]) NodeAssert.ok(engineSessionProblem(stdout));
});
