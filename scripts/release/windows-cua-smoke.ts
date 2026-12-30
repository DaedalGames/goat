// node scripts/release/windows-cua-smoke.ts --app-dir <installed app folder>
// Has the host of an installed Windows GOAT 2 start its packaged computer use driver both ways it does in use (the
// permission check of Settings, an engine session of an agent) and stop it. goat2-release.yml and
// goat2-windows-release.yml run it on the app their final installer installed.
import { spawn, spawnSync } from "node:child_process";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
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

function powershell(command: string, env: NodeJS.ProcessEnv = process.env) {
  return spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", command], { encoding: "utf8", env, windowsHide: true });
}

/** The running driver processes of this install. Their command lines are never read. */
function driverProcesses(binDir: string): string[] {
  const run = powershell("Get-CimInstance Win32_Process -Filter \"Name LIKE 'cua-driver%'\" | ForEach-Object { $_.Name + '|' + $_.ProcessId + '|' + $_.ExecutablePath }");
  if (run.status !== 0) throw new Error("listing the driver processes failed (" + run.status + ")");
  return run.stdout.split(/\r?\n/u).filter((line) => line.toLowerCase().includes("|" + binDir.toLowerCase() + "\\"))
    .map((line) => line.split("|").slice(0, 2).join(" pid "));
}

const IS_ELEVATED = "[Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)";

/** Runs this script again as a new standard user: the host refuses computer use as Administrator (ADR-0023), which a
 *  GitHub-hosted runner is. The user can read the app and is removed at the end. */
function runAsStandardUser(appDir: string): number {
  const out = join(mkdtempSync(join(tmpdir(), "goat2-cua-smoke-out-")), "out.txt");
  const run = powershell(`
    $ErrorActionPreference = 'Stop'
    $name = 'goat2-cua-smoke'
    $password = ConvertTo-SecureString ([guid]::NewGuid().ToString() + 'aA1!') -AsPlainText -Force
    New-LocalUser -Name $name -Password $password -AccountExpires (Get-Date).AddHours(1) | Out-Null
    try {
      Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name
      icacls.exe $env:SMOKE_APP /grant ($name + ':(OI)(CI)RX') | Out-Null
      if ($LASTEXITCODE -ne 0) { throw 'icacls failed' }
      $arguments = '"' + $env:SMOKE_SCRIPT + '" --app-dir "' + $env:SMOKE_APP + '"'
      $p = Start-Process -FilePath $env:SMOKE_NODE -ArgumentList $arguments -Credential ([pscredential]::new($name, $password)) \`
        -LoadUserProfile -WorkingDirectory $env:SystemRoot -WindowStyle Hidden -Wait -PassThru \`
        -RedirectStandardOutput $env:SMOKE_OUT -RedirectStandardError ($env:SMOKE_OUT + '.err')
      exit $p.ExitCode
    } finally {
      Remove-LocalUser -Name $name
    }`, { ...process.env, SMOKE_APP: appDir, SMOKE_NODE: process.execPath, SMOKE_OUT: out, SMOKE_SCRIPT: fileURLToPath(import.meta.url) });
  for (const path of [out, out + ".err"]) if (existsSync(path)) process.stdout.write(readFileSync(path, "utf8"));
  process.stderr.write(run.stderr ?? "");
  return run.status ?? 1;
}

async function main(): Promise<void> {
  const flag = process.argv.indexOf("--app-dir");
  const appDir = flag >= 0 ? process.argv[flag + 1] : undefined;
  if (process.platform !== "win32" || !appDir) throw new Error("usage (Windows only): windows-cua-smoke.ts --app-dir <installed app folder>");
  if (powershell(IS_ELEVATED).stdout.trim() !== "False") {
    if (process.env["GITHUB_ACTIONS"] !== "true" || process.env["RUNNER_ENVIRONMENT"] !== "github-hosted") {
      throw new Error("run this unelevated: GOAT refuses computer use as Administrator, and only a GitHub-hosted runner gets a user made for it");
    }
    // The new user is not an administrator, so its own run of this script goes on below.
    process.exitCode = runAsStandardUser(appDir);
    return;
  }
  // The long path: Windows lists a process by it, while a temp folder may be named by its short one.
  const binDir = join(realpathSync.native(appDir), "resources", "bin");
  for (const name of ["goat2-host.exe", "goat2.exe", "cua-driver.exe"]) {
    if (!existsSync(join(binDir, name))) throw new Error("the installed app has no resources\\bin\\" + name);
  }
  // A user started with other credentials inherits the starter's folders: name this user's own.
  const home = userInfo().homedir;
  const local = join(home, "AppData", "Local");
  const temp = join(local, "Temp");
  mkdirSync(temp, { recursive: true });
  const scratch = mkdtempSync(join(temp, "goat2-cua-smoke-"));
  const dataDir = join(scratch, "data");
  const logPath = join(scratch, "host.log");
  const env = cleanHostTestEnv({
    GOAT2_DATA_DIR: dataDir, GOAT2_HOST_PORT: "0", USERPROFILE: home, APPDATA: join(home, "AppData", "Roaming"), LOCALAPPDATA: local, TEMP: temp, TMP: temp,
  });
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
    if (check !== null) problems.push("permission check: " + check);
    else console.log("PASS permission check: the packaged driver answered");
    await gone("after the permission check");

    const repl = spawnSync(join(binDir, "goat2.exe"), ["repl", "return await screen.list_apps({})", "--timeout", "60000", "--json"], {
      env, encoding: "utf8", timeout: 90_000, windowsHide: true,
    });
    const session = engineSessionProblem(repl.stdout ?? "");
    const running = driverProcesses(binDir);
    if (session !== null) problems.push("engine session: " + session);
    else if (running.length === 0) problems.push("engine session: list_apps answered, but no driver of this install runs");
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
  // Only the driver's own lines: the rest of a host log can hold its token.
  const lines = readFileSync(logPath, "utf8").split(/\r?\n/u).filter((line) => line.includes("goat2_host::cua"));
  // The host checks at its own start too, and a later check can succeed after one that failed.
  if (lines.some((line) => line.includes("permissions check:"))) problems.push("the host logged a failed permission check");
  if (problems.length > 0) {
    console.error(["host log (computer use lines):", ...lines.slice(-40)].join("\n"));
    for (const problem of problems) console.error("::error::Windows computer use driver: " + problem);
    process.exitCode = 1;
  } else {
    console.log("PASS clean stop: the host exited 0 and no driver process is left");
  }
  rmSync(scratch, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
}

if (process.argv[1] !== undefined && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
