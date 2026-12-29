//! Pinned device toolchain management (`expo-device-hub`).
//!
//! Port of GOAT 1 `DeviceToolchain.ts` and `deviceToolMaintenance.ts` (`916b5ccc1b2`).
//! Loads exact pinned package versions from `apps/server/src/device/deviceToolVersions.json`
//! at compile time, installs lazily into `<dataDir>/tools/<pkg>/<ver>/` via atomic temp staging
//! + `.install-complete` sentinel, and reports local host platform/tool diagnostics.

#[cfg(not(windows))]
use std::path::Path;
use std::time::Duration;

use tokio::process::Command;

use super::{DeviceHostDiagnostics, DevicePlatform, DevicePlatformAvailability};

mod install;
mod path_lookup;
mod paths;

pub use install::{ensure_device_hub, inspect_tool_versions, prune_old_tool_versions};
pub(crate) use path_lookup::android_platform_availability_from;
#[cfg(any(windows, test))]
use path_lookup::windows_command_on_path;
pub use path_lookup::{
    AndroidSdkDiscovery, AndroidSdkInfo, AndroidTool, android_avds_available,
    device_host_env_overrides_os, discover_android_sdk, find_android_java_home, find_android_sdk,
    find_android_sdk_root, find_command_on_path, is_command_available, resolve_node_executable,
};
pub use paths::{
    DEVICE_HUB_PACKAGE, DeviceHelperPaths, DeviceToolKind, DeviceToolPaths, PinnedToolVersions,
    device_hub_version, device_state_dir, hub_tool_paths, is_device_hub_installed,
    is_tool_installed_at, pinned_versions, resolve_helper_paths, staging_dir_path, tool_paths_for,
};

const INSTALL_TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub(super) enum InstallerSpawnError {
    NotFound,
    Other(String),
}

// Keep the fenced `Command::new` call and `fenced_start::` guard in `toolchain.rs` so
// `vault_fence_starts.rs` allowlist verification stays exact.
pub(super) async fn run_installer_command(
    program: &str,
    args: &[&str],
) -> Result<std::process::Output, InstallerSpawnError> {
    // A bare `npm` never reaches Node's `npm.cmd` on Windows: std appends only `.exe`. Spawn the
    // PATHEXT match from an absolute PATH entry instead; std quotes a `.cmd` target's arguments and
    // refuses ones cmd.exe would reinterpret (docs/design/windows-landmine-audit.md WA-2).
    #[cfg(windows)]
    let target = find_command_on_path(program).ok_or(InstallerSpawnError::NotFound)?;
    #[cfg(not(windows))]
    let target = goat2_host_kit::fenced_start::unchangeable(Path::new(program))
        .await
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => InstallerSpawnError::NotFound,
            _ => InstallerSpawnError::Other(error.to_string()),
        })?;
    let mut cmd = Command::new(target);
    use goat2_engine_api::spawn_guard::NoConsoleWindow;
    cmd.no_console_window();
    cmd.args(args)
        .env("FORCE_COLOR", "0")
        .env("NO_COLOR", "1")
        .kill_on_drop(true);
    // On Windows the job in `tree` holds npm and every lifecycle script it starts: it is closed
    // when npm exits (a script holding the pipes cannot stall the read) and dropped with this
    // future on a timeout, which ends them all (WA-3).
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let spawned = goat2_engine_api::spawn_guard::ProcessTree::spawn(&mut cmd, |cmd| {
        goat2_engine_api::spawn_guard::spawn_locked(|| cmd.spawn())
    });
    let fut = async move {
        let (child, tree) = spawned?;
        tree.wait_with_output(child).await
    };
    match tokio::time::timeout(INSTALL_TIMEOUT, fut).await {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(InstallerSpawnError::NotFound)
        }
        Ok(Err(err)) => Err(InstallerSpawnError::Other(err.to_string())),
        Err(_) => Err(InstallerSpawnError::Other(format!(
            "{program} timed out after {} seconds",
            INSTALL_TIMEOUT.as_secs()
        ))),
    }
}

/// Evaluate platform availability matching v1 `LocalDeviceHost.ts:108-122`.
pub fn platform_availability(platform: DevicePlatform) -> DevicePlatformAvailability {
    match platform {
        DevicePlatform::Ios => {
            if !cfg!(target_os = "macos") {
                return DevicePlatformAvailability {
                    platform,
                    available: false,
                    reason: Some("iOS Simulators need macOS with Xcode.".to_owned()),
                };
            }
            if !is_command_available("xcrun") {
                return DevicePlatformAvailability {
                    platform,
                    available: false,
                    reason: Some("Xcode command line tools were not found.".to_owned()),
                };
            }
            DevicePlatformAvailability {
                platform,
                available: true,
                reason: None,
            }
        }
        DevicePlatform::Android => android_platform_availability_from(&discover_android_sdk()),
    }
}

/// Produce local host diagnostics (xcrun, node, platform availability).
pub fn diagnose_local_host() -> DeviceHostDiagnostics {
    let xcrun_available = cfg!(target_os = "macos") && is_command_available("xcrun");
    let node_path = resolve_node_executable();
    let node_available = node_path.is_some();
    let platforms = vec![
        platform_availability(DevicePlatform::Ios),
        platform_availability(DevicePlatform::Android),
    ];
    let detail = if !node_available {
        Some("Node.js was not found on PATH. Local device support requires Node.js.".to_owned())
    } else if !platforms.iter().any(|p| p.available) {
        platforms.iter().find_map(|p| p.reason.clone())
    } else {
        None
    };
    DeviceHostDiagnostics {
        xcrun_available,
        node_available,
        node_path: node_path.map(|p| p.to_string_lossy().into_owned()),
        platforms,
        detail,
    }
}

#[cfg(test)]
mod tests;
