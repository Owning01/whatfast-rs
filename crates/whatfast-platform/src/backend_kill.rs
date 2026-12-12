//! Limpieza de procesos `whatfast-backend` colgados y locks de perfil.

use std::path::Path;
use std::time::Duration;

/// Termina procesos `whatfast-backend` residuales que puedan estar reteniendo el
/// lock del perfil y limpia los archivos de lock antes de relanzar el sidecar.
pub fn kill_stray_backends(data_dir: &Path) -> usize {
    let killed = kill_platform_backends();
    std::thread::sleep(Duration::from_millis(if killed > 0 { 250 } else { 80 }));
    for name in ["backend.lock", ".profile.lock"] {
        let _ = std::fs::remove_file(data_dir.join(name));
    }
    killed
}

#[cfg(windows)]
fn kill_platform_backends() -> usize {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
                WaitForSingleObject,
            },
        },
    };

    let current_pid = std::process::id();
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return 0;
    }

    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut killed = 0usize;

    let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while has_entry {
        let pid = entry.th32ProcessID;
        if pid != 0 && pid != current_pid {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
            if name.starts_with("whatfast-backend") {
                let handle =
                    unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
                if !handle.is_null() {
                    if unsafe { TerminateProcess(handle, 1) } != 0 {
                        unsafe {
                            WaitForSingleObject(handle, 1500);
                        }
                        killed += 1;
                    }
                    unsafe {
                        CloseHandle(handle);
                    }
                }
            }
        }
        has_entry = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }

    unsafe {
        CloseHandle(snapshot);
    }
    killed
}

#[cfg(not(windows))]
fn kill_platform_backends() -> usize {
    let ok = std::process::Command::new("pkill")
        .args(["-9", "-f", "whatfast-backend"])
        .status()
        .is_ok_and(|status| status.success());
    usize::from(ok)
}
