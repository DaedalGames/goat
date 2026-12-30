// Starts the computer use driver of an installed Windows GOAT 2 the two ways its host does, and stops it again.
// Both release routes run this on the app their installer installed: goat2-release.yml (unsigned) and
// goat2-windows-release.yml (after SignPath signed it).
//
//   node scripts/release/windows-cua-smoke.ts --app-dir <installed app folder>
//
// 1. The permission check of Settings > Computer use (command computer_use_permissions): the driver over stdio (rmcp).
// 2. An engine session (goat2 repl, screen.list_apps): the driver as the embedded daemon.
// Either start needs the driver's answer to the handshake, with the pinned version, and to one tool call. No driver
// process may outlive the check or the host. A host of its own runs in a scratch data folder.
import { spawn, spawnSync } from "node:child_process";
import { closeSync, existsSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { cleanHostTestEnv } from "../../apps/desktop/src/test-fixtures/cleanTestEnv.ts";
import { HostSocket } from "../lib/mobile-e2e/host-client.ts";

/** Why this `computer_use_permissions` answer does not prove a started driver, or null when it does. */
export function permissionCheckProblem(value: Record<string, unknown>): string | null {
  const answer = value["computerUsePermissions"] as Record<string, unknown> | undefined;
  // Only a driver that finished the handshake and answered check_permissions gets either state on Windows.
  if (answer?.["state"] === "ready" || answer?.["state"] === "permission_missing") return null;
  return "state " + String(answer?.["state"]) + ": " + String(answer?.["nextStep"]) + " " + String(answer?.["diagnosticReason"] ?? "");
}

/** Why this `goat2 repl --json` output of `return await screen.list_apps({})` does not prove an engine session, or null. */
export function engineSessionProblem(stdout: string): string | null {
  let output: { ok?: unknown; result?: unknown; error?: unknown };
  try {
    output = JSON.parse(stdout) as typeof output;
  } catch {
    return "goat2 repl printed no JSON";
  }
  if (output.ok !== true) return JSON.stringify(output.error ?? "no error given");
  const apps = Array.isArray(output.result) ? output.result : (output.result as { apps?: unknown } | null)?.apps;
  return Array.isArray(apps) ? null : "list_apps returned no app list";
}

async function waitFor<T>(what: string, timeoutMs: number, probe: () => T | undefined): Promise<T> {
  for (const deadline = Date.now() + timeoutMs; ; ) {
    const value = probe();
    if (value !== undefined) return value;
    if (Date.now() > deadline) throw new Error("timed out after " + timeoutMs + " ms waiting for " + what);
    await new Promise((r) => setTimeout(r, 250));
  }
}

/** The running driver processes of this install. Their command lines are never read. */
function driverProcesses(binDir: string): string[] {
  const query = "Get-CimInstance Win32_Process -Filter \"Name LIKE 'cua-driver%'\" | ForEach-Object { $_.Name + '|' + $_.ProcessId + '|' + $_.ExecutablePath }";
  const run = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", query], { encoding: "utf8", windowsHide: true });
  if (run.status !== 0) throw new Error("listing the driver processes failed (" + run.status + ")");
  return run.stdout.split(/\r?\n/u).filter((line) => line.toLowerCase().includes("|" + binDir.toLowerCase() + "\\"))
    .map((line) => line.split("|").slice(0, 2).join(" pid "));
}

async function main(): Promise<void> {
  const flag = process.argv.indexOf("--app-dir");
  const appDir = flag >= 0 ? process.argv[flag + 1] : undefined;
  if (process.platform !== "win32" || !appDir) throw new Error("usage (Windows only): windows-cua-smoke.ts --app-dir <installed app folder>");
  // The long path: Windows lists a process by it, while a temp folder may be named by its short one.
  const binDir = join(realpathSync.native(appDir), "resources", "bin");
  for (const name of ["goat2-host.exe", "goat2.exe", "cua-driver.exe"]) {
    if (!existsSync(join(binDir, name))) throw new Error("the installed app has no resources\\bin\\" + name);
  }
  const scratch = mkdtempSync(join(tmpdir(), "goat2-cua-smoke-"));
  const dataDir = join(scratch, "data");
  const logPath = join(scratch, "host.log");
  const env = cleanHostTestEnv({ GOAT2_DATA_DIR: dataDir, GOAT2_HOST_PORT: "0" });
  const log = openSync(logPath, "w");
  // The host stops when its stdin closes, as when the desktop app quits.
  const host = spawn(join(binDir, "goat2-host.exe"), [], { env, stdio: ["pipe", log, log], windowsHide: true });
  const problems: string[] = [];
  const gone = (when: string) => waitFor("the driver to be gone " + when, 15_000, () => (driverProcesses(binDir).length === 0 ? true : undefined))
    .catch(() => problems.push("left running " + when + ": " + driverProcesses(binDir).join(", ")));
  try {
    const record = await waitFor("host.json", 90_000, () => {
      if (host.exitCode !== null) throw new Error("goat2-host exited with " + host.exitCode);
      try {
        return JSON.parse(readFileSync(join(dataDir, "host.json"), "utf8")) as { port: number; token: string };
      } catch {
        return undefined;
      }
    });
    const socket = await HostSocket.connect(record.port, record.token);
    // The host answers "still checking" after 8 s and joins the same check when asked again.
    let check: string | null = "not asked";
    for (const deadline = Date.now() + 45_000; check !== null && Date.now() < deadline; ) {
      check = permissionCheckProblem(await socket.command({ type: "computer_use_permissions" }));
      if (check !== null && !check.includes("still checking")) break;
    }
    socket.close();
    if (check !== null) problems.push("permission check (stdio): " + check);
    else console.log("PASS permission check: the packaged driver answered over stdio");
    await gone("after the permission check");

    const repl = spawnSync(join(binDir, "goat2.exe"), ["repl", "return await screen.list_apps({})", "--timeout", "60000", "--json"], {
      env, encoding: "utf8", timeout: 90_000, windowsHide: true,
    });
    const session = engineSessionProblem(repl.stdout ?? "");
    const running = driverProcesses(binDir);
    if (session !== null) problems.push("engine session (embedded daemon): " + session);
    else if (running.length === 0) problems.push("engine session (embedded daemon): list_apps answered, but no driver of this install runs");
    else console.log("PASS engine session: the packaged driver listed the apps (" + running.join(", ") + ")");
  } catch (error) {
    problems.push(String(error));
  }
  host.stdin?.end();
  await waitFor("goat2-host to stop", 60_000, () => (host.exitCode !== null || host.signalCode !== null ? true : undefined)).catch((error: unknown) => {
    problems.push(String(error));
    host.kill();
  });
  if (host.exitCode !== 0) problems.push("goat2-host ended with " + String(host.exitCode ?? host.signalCode));
  await gone("after the host stopped");
  closeSync(log);
  if (problems.length > 0) {
    // Only the driver's own lines: the rest of a host log can hold its token.
    const lines = readFileSync(logPath, "utf8").split(/\r?\n/u).filter((line) => line.includes("goat2_host::cua"));
    console.error(["host log (computer use lines):", ...lines.slice(-40)].join("\n"));
    for (const problem of problems) console.error("::error::Windows computer use driver: " + problem);
    process.exitCode = 1;
  } else {
    console.log("PASS clean stop: the host exited 0 and no driver process is left");
  }
  rmSync(scratch, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
}

if (process.argv[1] !== undefined && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
