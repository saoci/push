//! Container-only bootstrap. Run before Tokio creates any worker threads.
use std::{
    fs::{OpenOptions, Permissions},
    io::{self, ErrorKind},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown},
    path::Path,
};

const SERVICE_ID: u32 = 65532;

fn secure(path: &Path, directory: bool, id: u32) -> io::Result<()> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | if directory { libc::O_DIRECTORY } else { 0 };
    let file = match OpenOptions::new().read(true).custom_flags(flags).open(path) {
        Err(e) if !directory && e.kind() == ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let meta = file.metadata()?;
    if !directory && (!meta.is_file() || meta.nlink() != 1) {
        return Err(io::Error::other("expected a regular, unshared file"));
    }
    // Operate on the checked descriptor, never recursively on the host mount.
    let mode = if directory { 0o700 } else { 0o600 };
    if meta.mode() & 0o7777 != mode {
        file.set_permissions(Permissions::from_mode(mode))?;
    }
    if meta.uid() != id || meta.gid() != id {
        fchown(&file, Some(id), Some(id))?;
    }
    Ok(())
}

fn prepare(dir: &Path, id: u32) -> io::Result<()> {
    secure(dir, true, id)?;
    for name in [
        "admin.token",
        "push.db",
        "push.db-wal",
        "push.db-shm",
        "push.db-journal",
    ] {
        secure(&dir.join(name), false, id)
            .map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))?;
    }
    Ok(())
}

pub fn initialize() -> io::Result<()> {
    // SAFETY: single-threaded startup, before opening sockets or starting Tokio.
    unsafe {
        libc::umask(0o077);
        if libc::geteuid() != 0 {
            return Ok(());
        }
    }
    prepare(Path::new("/data"), SERVICE_ID)
        .map_err(|e| io::Error::new(e.kind(), format!("Cannot initialize /data: {e}")))?;
    // SAFETY: clear supplementary groups before dropping the primary GID and UID.
    // A zero-length group list requires no memory. Abort startup on any failure.
    unsafe {
        if libc::setgroups(0, std::ptr::null()) != 0
            || libc::setgid(SERVICE_ID) != 0
            || libc::setuid(SERVICE_ID) != 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn rejects_links_and_leaves_unrelated_files_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let other = dir.join("unrelated");
        fs::write(&other, b"untouched").unwrap();
        let mode = fs::metadata(&other).unwrap().mode();
        let token = dir.join("admin.token");
        symlink(&other, &token).unwrap();
        assert!(secure(&token, false, SERVICE_ID).is_err());
        fs::remove_file(&token).unwrap();
        fs::hard_link(&other, &token).unwrap();
        assert!(secure(&token, false, SERVICE_ID).is_err());
        assert_eq!(fs::metadata(&other).unwrap().mode(), mode);
        assert_eq!(fs::read(other).unwrap(), b"untouched");
    }
}
