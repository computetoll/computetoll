//! Platform config and data locations.
//!
//! `COMPUTE_TOLL_HOME` overrides everything (useful for tests and demos):
//! config lives in `$COMPUTE_TOLL_HOME/config`, data in `$COMPUTE_TOLL_HOME/data`.
//! Otherwise the platform conventions from the `directories` crate apply.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const HOME_ENV: &str = "COMPUTE_TOLL_HOME";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl Paths {
    pub fn resolve() -> io::Result<Paths> {
        if let Some(home) = std::env::var_os(HOME_ENV).filter(|v| !v.is_empty()) {
            return Ok(Paths::under(Path::new(&home)));
        }
        let dirs = directories::ProjectDirs::from("org", "computetoll", "compute-toll")
            .ok_or_else(|| io::Error::other("could not determine a home directory"))?;
        Ok(Paths {
            config_dir: dirs.config_dir().to_path_buf(),
            data_dir: dirs.data_dir().to_path_buf(),
        })
    }

    pub fn under(home: &Path) -> Paths {
        Paths {
            config_dir: home.join("config"),
            data_dir: home.join("data"),
        }
    }

    pub fn policy_file(&self) -> PathBuf {
        self.config_dir.join("compute-toll.yaml")
    }
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("config.yaml")
    }
    pub fn identities_file(&self) -> PathBuf {
        self.config_dir.join("identities.yaml")
    }
    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join("compute-toll.db")
    }

    pub fn is_initialized(&self) -> bool {
        self.policy_file().is_file() && self.settings_file().is_file()
    }

    /// Create config and data directories, owner-only on Unix.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        for d in [&self.config_dir, &self.data_dir] {
            std::fs::create_dir_all(d)?;
            restrict_dir(d)?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn restrict_dir(p: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))
}
#[cfg(not(unix))]
fn restrict_dir(_p: &Path) -> io::Result<()> {
    Ok(())
}

/// Atomically write a file readable only by the owner (0600 on Unix).
///
/// The temporary file has a unique random name and is created exclusively
/// (`create_new`), so concurrent writers cannot clobber each other's temp
/// file and a pre-existing file or symlink at that name is never followed.
pub fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(
        ".{file_name}.{}.tmp",
        compute_toll_core::ids::new_id("w")
    ));
    let result = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Restrict an existing file to the owner (used for the SQLite database).
pub fn restrict_file(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
