//! Where the profile lives, per platform.
//!
//! port: taken from the origin's `desktop/src/paths.rs`. The only change is
//! the visibility: the origin kept the paths crate-private because the
//! application was a single binary; here the user interface crate is a
//! different crate, so the two entry points are public.

use std::{env, ffi::OsString, path::PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DirectoryKind {
    Config,
    Data,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Platform {
    Linux,
    MacOs,
    Windows,
}

fn current_platform() -> Platform {
    if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::MacOs
    } else {
        Platform::Linux
    }
}

/// The environment variable that names the account of this run.
///
/// Un perfil es una cuenta aparte: tiene su configuracion, su base y su
/// sesion vinculada en `<raiz>/profiles/<nombre>`, asi que dos cuentas
/// conviven sin verse.
pub const PROFILE_VARIABLE: &str = "WHATFAST_PROFILE";

/// The root of a directory kind, before the profile: `%APPDATA%\whatfast`
/// on Windows, the folder of `WHATFAST_CONFIG_DIR` when it is set.
///
/// The profile is not applied here: the list of the accounts of the disk
/// needs the folder that holds all of them.
pub fn config_root() -> PathBuf {
    resolve_app_root(
        DirectoryKind::Config,
        current_platform(),
        |name| env::var_os(name),
        env::temp_dir(),
    )
    .0
}

/// The root of the local data, before the profile.
pub fn data_root() -> PathBuf {
    resolve_app_root(
        DirectoryKind::Data,
        current_platform(),
        |name| env::var_os(name),
        env::temp_dir(),
    )
    .0
}

/// The folder of the profiles of a root.
///
/// It is the same name that `resolve_app_dir` appends, so the list and the
/// launch agree on where an account lives.
pub fn profiles_folder(root: &std::path::Path) -> PathBuf {
    root.join("profiles")
}

/// Returns the root of a directory kind and whether a variable fixed it.
///
/// A folder fixed by `WHATFAST_CONFIG_DIR` or `WHATFAST_DATA_DIR` is not
/// split by profile: the variable names the folder the user wants.
fn resolve_app_root(
    kind: DirectoryKind,
    platform: Platform,
    mut variable: impl FnMut(&str) -> Option<OsString>,
    fallback: PathBuf,
) -> (PathBuf, bool) {
    let override_name = match kind {
        DirectoryKind::Config => "WHATFAST_CONFIG_DIR",
        DirectoryKind::Data => "WHATFAST_DATA_DIR",
    };
    if let Some(path) = variable(override_name) {
        return (path.into(), true);
    }

    let base = match platform {
        Platform::Windows => variable(match kind {
            DirectoryKind::Config => "APPDATA",
            DirectoryKind::Data => "LOCALAPPDATA",
        })
        .map(PathBuf::from),
        Platform::MacOs => variable("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library/Application Support")),
        Platform::Linux => variable(match kind {
            DirectoryKind::Config => "XDG_CONFIG_HOME",
            DirectoryKind::Data => "XDG_DATA_HOME",
        })
        .map(PathBuf::from)
        .or_else(|| {
            variable("HOME").map(PathBuf::from).map(|home| {
                home.join(match kind {
                    DirectoryKind::Config => ".config",
                    DirectoryKind::Data => ".local/share",
                })
            })
        }),
    };
    (base.unwrap_or(fallback).join("whatfast"), false)
}

fn resolve_app_dir(
    kind: DirectoryKind,
    platform: Platform,
    variable: impl FnMut(&str) -> Option<OsString>,
    fallback: PathBuf,
) -> PathBuf {
    let (root, fixed) = resolve_app_root(kind, platform, variable, fallback);
    if fixed {
        return root;
    }
    match env::var(PROFILE_VARIABLE) {
        Ok(profile) if !profile.trim().is_empty() => profiles_folder(&root).join(profile.trim()),
        _ => root,
    }
}

/// The directory of the configuration profile.
pub fn config_dir() -> PathBuf {
    resolve_app_dir(
        DirectoryKind::Config,
        current_platform(),
        |name| env::var_os(name),
        env::temp_dir(),
    )
}

/// The directory of the local data (media cache, logs).
pub fn data_dir() -> PathBuf {
    resolve_app_dir(
        DirectoryKind::Data,
        current_platform(),
        |name| env::var_os(name),
        env::temp_dir(),
    )
}
