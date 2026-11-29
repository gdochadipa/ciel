//! Fixed-target configuration publication; no caller-selected paths or permissions.
use crate::{
    application::ports::{RegistrySetupPort, RegistrySetupSnapshot, RegistrySetupWrite},
    domain::{
        error::{CoreError, ErrorKind},
        registry::Registry,
    },
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::{Component, Path, PathBuf},
};

const LIMIT: usize = 1024 * 1024;
fn unavailable() -> CoreError {
    CoreError(ErrorKind::Unavailable, "setup_registry_unavailable")
}

/// One held, private state directory and its fixed registry.json target.
pub struct SetupRegistry {
    path: PathBuf,
    directory: File,
}

impl SetupRegistry {
    /// Open a source-management adapter that holds no additional runtime handle.
    ///
    /// Protected runtime authority already pins the state directory. Each bounded
    /// synchronous IO reopens and checks its original identity, then closes every
    /// handle before an await or the next runtime descriptor observation.
    ///
    /// # Errors
    /// Rejects unsafe directories using the same policy as setup-only publication.
    pub fn open_transient(path: &Path) -> Result<impl RegistrySetupPort, CoreError> {
        let held = Self::open(path)?;
        let metadata = held.directory.metadata().map_err(|_| unavailable())?;
        Ok(TransientRegistry {
            path: path.into(),
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
    /// Hold a private directory, validating each ancestor without following links.
    ///
    /// # Errors
    /// Rejects relative paths, unsafe directories and ownership/mode mismatches.
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        let directory = open_directory(path)?;
        Ok(Self {
            path: path.into(),
            directory,
        })
    }
    fn check(&self) -> Result<(), CoreError> {
        let now = open_directory(&self.path)?
            .metadata()
            .map_err(|_| unavailable())?;
        let held = self.directory.metadata().map_err(|_| unavailable())?;
        if now.dev() != held.dev() || now.ino() != held.ino() {
            return Err(unavailable());
        }
        Ok(())
    }
    fn read(&self, durable: bool) -> Result<RegistrySetupSnapshot, CoreError> {
        self.check()?;
        let file = relative(
            &self.directory,
            c"registry.json",
            libc::O_RDONLY | libc::O_NONBLOCK,
            0,
        );
        let mut file = match file {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if durable {
                    self.directory.sync_all().map_err(|_| unavailable())?;
                }
                return Ok(RegistrySetupSnapshot {
                    registry: None,
                    revision: "absent".into(),
                });
            }
            Err(_) => return Err(unavailable()),
        };
        let meta = file.metadata().map_err(|_| unavailable())?;
        if !meta.is_file()
            || meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o7777 != 0o600
            || meta.nlink() != 1
            || meta.len() > LIMIT as u64
        {
            return Err(unavailable());
        }
        let mut bytes = Vec::new();
        (&mut file)
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| unavailable())?;
        if bytes.len() > LIMIT {
            return Err(unavailable());
        }
        let registry: Registry = super::config::decode(&bytes).map_err(|_| unavailable())?;
        registry
            .validate()
            .map_err(|_| CoreError(ErrorKind::Forbidden, "setup_invalid_registry"))?;
        if durable {
            file.sync_all().map_err(|_| unavailable())?;
            self.directory.sync_all().map_err(|_| unavailable())?;
        }
        self.check()?;
        Ok(RegistrySetupSnapshot {
            registry: Some(registry),
            revision: format!("{:x}", Sha256::digest(bytes)),
        })
    }
    fn write(&self, revision: &str, registry: &Registry) -> RegistrySetupWrite {
        use RegistrySetupWrite::*;
        if registry.validate().is_err() {
            return KnownFailure;
        }
        let Ok(bytes) = serde_json::to_vec_pretty(registry) else {
            return KnownFailure;
        };
        if bytes.len() > LIMIT {
            return KnownFailure;
        }
        match self.read(false) {
            Ok(current) if current.revision == revision => (),
            Ok(_) => return Conflict,
            Err(_) => return KnownFailure,
        }
        let name = std::ffi::CString::new(format!(".ciel-registry-{}", uuid::Uuid::new_v4()))
            .expect("UUID has no NUL");
        let Ok(mut file) = relative(
            &self.directory,
            &name,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            0o600,
        ) else {
            return KnownFailure;
        };
        let result = (|| {
            if file
                .write_all(&bytes)
                .and_then(|()| file.sync_all())
                .is_err()
            {
                return KnownFailure;
            }
            match self.read(false) {
                Ok(current) if current.revision == revision => (),
                Ok(_) => return Conflict,
                Err(_) => return KnownFailure,
            }
            // The journal lock serializes Ciel writers; before-image checking also
            // detects completed external edits. No filesystem CAS against root is claimed.
            let renamed = unsafe {
                libc::renameat(
                    self.directory.as_raw_fd(),
                    name.as_ptr(),
                    self.directory.as_raw_fd(),
                    c"registry.json".as_ptr(),
                )
            };
            if renamed != 0 {
                // Once rename was attempted, conservatively observe even an IO
                // error instead of claiming the target definitely stayed unchanged.
                return Uncertain;
            }
            if self.directory.sync_all().is_err() {
                return Uncertain;
            }
            match self.read(true) {
                Ok(current) if current.revision == format!("{:x}", Sha256::digest(&bytes)) => {
                    Applied
                }
                _ => Uncertain,
            }
        })();
        // Only this operation's exclusive temporary name can be removed.
        let _ = unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) };
        result
    }
}

struct TransientRegistry {
    path: PathBuf,
    device: u64,
    inode: u64,
}
impl TransientRegistry {
    fn open(&self) -> Result<SetupRegistry, CoreError> {
        let current = SetupRegistry::open(&self.path)?;
        let metadata = current.directory.metadata().map_err(|_| unavailable())?;
        if metadata.dev() != self.device || metadata.ino() != self.inode {
            return Err(unavailable());
        }
        Ok(current)
    }
}
impl RegistrySetupPort for TransientRegistry {
    fn snapshot(&self) -> Result<RegistrySetupSnapshot, CoreError> {
        self.open()?.snapshot()
    }
    fn observe(&self) -> Result<RegistrySetupSnapshot, CoreError> {
        self.open()?.observe()
    }
    fn publish(&self, revision: &str, registry: &Registry) -> RegistrySetupWrite {
        match self.open() {
            Ok(target) => target.publish(revision, registry),
            Err(_) => RegistrySetupWrite::KnownFailure,
        }
    }
}

impl RegistrySetupPort for SetupRegistry {
    fn snapshot(&self) -> Result<RegistrySetupSnapshot, CoreError> {
        self.read(false)
    }
    fn observe(&self) -> Result<RegistrySetupSnapshot, CoreError> {
        self.read(true)
    }
    fn publish(&self, revision: &str, registry: &Registry) -> RegistrySetupWrite {
        self.write(revision, registry)
    }
}

fn relative(
    directory: &File,
    name: &std::ffi::CStr,
    flags: i32,
    mode: libc::mode_t,
) -> std::io::Result<File> {
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn open_directory(path: &Path) -> Result<File, CoreError> {
    use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
    if !path.is_absolute() {
        return Err(unavailable());
    }
    let mut dir = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open("/")
        .map_err(|_| unavailable())?;
    for component in path.components().skip(1) {
        let Component::Normal(name) = component else {
            return Err(unavailable());
        };
        let name = std::ffi::CString::new(name.as_bytes()).map_err(|_| unavailable())?;
        dir = relative(&dir, &name, libc::O_RDONLY | libc::O_DIRECTORY, 0)
            .map_err(|_| unavailable())?;
        let meta = dir.metadata().map_err(|_| unavailable())?;
        // A root-owned sticky temporary ancestor cannot be renamed by another UID.
        let sticky = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
        if (meta.uid() != 0 && meta.uid() != unsafe { libc::geteuid() })
            || (meta.mode() & 0o022 != 0 && !sticky)
        {
            return Err(unavailable());
        }
    }
    let meta = dir.metadata().map_err(|_| unavailable())?;
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o7777 != 0o700 {
        return Err(unavailable());
    }
    Ok(dir)
}
