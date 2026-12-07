//! Machine identity for the effective binding of one protected runtime snapshot.
use crate::infrastructure::service_check::{FileKind, Files};

const MACHINE_ID: &str = "/etc/machine-id";

/// Once-read host identity bound to this snapshot's retained inode.
#[derive(Default)]
pub(super) struct MachineIdentity {
    value: Option<String>,
}

impl MachineIdentity {
    /// Revalidate held inputs before reusing data from the same snapshot.
    pub(super) fn get(&mut self, files: &mut impl Files) -> Result<String, &'static str> {
        files.confirm()?;
        // Workspace admission recomputes the read binding after promotion.
        // Retain the value per snapshot; SafeFiles must still reject aliases.
        if let Some(value) = &self.value {
            return Ok(value.clone());
        }
        files.open(MACHINE_ID, FileKind::Read)?;
        let bytes = files.read(MACHINE_ID)?;
        let value = std::str::from_utf8(&bytes).map_err(|_| "machine_identity_invalid")?;
        let value = value.strip_suffix('\n').unwrap_or(value);
        if value.len() != 32
            || value.bytes().all(|b| b == b'0')
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("machine_identity_invalid");
        }
        files.confirm()?;
        self.value = Some(value.to_owned());
        Ok(value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::service_check::Stamp;

    struct PinnedFile {
        body: Vec<u8>,
        opens: usize,
        reads: usize,
        changed: bool,
        change_on_read: bool,
    }

    impl PinnedFile {
        fn new(body: &[u8]) -> Self {
            Self {
                body: body.into(),
                opens: 0,
                reads: 0,
                changed: false,
                change_on_read: false,
            }
        }
    }

    impl Files for PinnedFile {
        fn open(&mut self, path: &str, kind: FileKind) -> Result<Stamp, &'static str> {
            assert_eq!((path, kind), (MACHINE_ID, FileKind::Read));
            self.opens += 1;
            if self.opens != 1 {
                return Err("input_alias");
            }
            Ok(Stamp {
                uid: 0,
                gid: 0,
                mode: 0o444,
                device: 1,
                inode: 1,
                links: 1,
                directory: false,
                size: self.body.len() as u64,
                modified: (1, 0),
                changed: (1, 0),
            })
        }
        fn read(&mut self, path: &str) -> Result<Vec<u8>, &'static str> {
            assert_eq!(path, MACHINE_ID);
            self.reads += 1;
            self.changed |= self.change_on_read;
            Ok(self.body.clone())
        }
        fn hash(&mut self, _: &str) -> Result<String, &'static str> {
            panic!("unexpected hash")
        }
        fn directories(&self) -> Vec<Stamp> {
            panic!("unexpected directory enumeration")
        }
        fn confirm(&self) -> Result<(), &'static str> {
            if self.changed {
                Err("file_changed")
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn workspace_rebinding_reuses_the_same_once_read_machine_identity() {
        let mut file = PinnedFile::new(b"0123456789abcdef0123456789abcdef\n");
        let mut identity = MachineIdentity::default();
        let readonly_binding_input = identity.get(&mut file).unwrap();
        let workspace_binding_input = identity.get(&mut file).unwrap();
        assert_eq!(readonly_binding_input, "0123456789abcdef0123456789abcdef");
        assert_eq!(workspace_binding_input, readonly_binding_input);
        assert_eq!((file.opens, file.reads), (1, 1));
    }

    #[test]
    fn reusing_a_value_still_revalidates_the_pinned_files() {
        let mut file = PinnedFile::new(b"0123456789abcdef0123456789abcdef");
        let mut identity = MachineIdentity::default();
        identity.get(&mut file).unwrap();
        file.changed = true;
        assert_eq!(identity.get(&mut file), Err("file_changed"));
        assert_eq!((file.opens, file.reads), (1, 1));
    }

    #[test]
    fn another_snapshot_reads_its_own_identity() {
        for value in [
            b"0123456789abcdef0123456789abcdef",
            b"abcdef0123456789abcdef0123456789",
        ] {
            let mut file = PinnedFile::new(value);
            let mut identity = MachineIdentity::default();
            assert_eq!(identity.get(&mut file).unwrap().as_bytes(), value);
            assert_eq!((file.opens, file.reads), (1, 1));
        }
    }

    #[test]
    fn a_change_during_the_first_read_never_publishes_a_cached_identity() {
        let mut file = PinnedFile::new(b"0123456789abcdef0123456789abcdef");
        file.change_on_read = true;
        let mut identity = MachineIdentity::default();
        assert_eq!(identity.get(&mut file), Err("file_changed"));
        assert_eq!(identity.value, None);
        assert_eq!((file.opens, file.reads), (1, 1));
    }

    #[test]
    fn invalid_machine_identity_never_becomes_a_cached_value() {
        for body in [
            &b"00000000000000000000000000000000"[..],
            b"ABCDEF0123456789ABCDEF0123456789AB",
            b"0123456789abcdef0123456789abcdef\n\n",
            b"short",
            &[0xff; 32],
        ] {
            let mut file = PinnedFile::new(body);
            let mut identity = MachineIdentity::default();
            assert_eq!(identity.get(&mut file), Err("machine_identity_invalid"));
            assert_eq!(identity.value, None);
        }
    }

    #[test]
    fn an_existing_alias_is_not_a_machine_identity_cache() {
        let mut file = PinnedFile::new(b"0123456789abcdef0123456789abcdef");
        file.opens = 1;
        assert_eq!(
            MachineIdentity::default().get(&mut file),
            Err("input_alias")
        );
        assert_eq!(file.reads, 0);
    }
}
