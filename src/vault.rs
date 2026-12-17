//! Single-writer encrypted local state for one desktop profile.

use argon2::{Algorithm, Argon2, Block, Params, Version};
use directories::ProjectDirs;
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;

// v1 fixes the KDF and cipher. Layout: magic, salt, nonce, ciphertext, tag.
const MAGIC: &[u8; 8] = b"EWVAULT\x01";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
pub(crate) const MAX_RECORD: usize = 256 * 1024 * 1024;
const CORRUPT: &str = "The local vault is damaged or uses an unsupported format.";
const READ: &str = "Cannot read the local vault. Check the storage location and permissions.";
const SAVE: &str = "Cannot confirm the vault was saved. Check disk space and unlock again.";
const CRYPTO: &str = "Cannot protect the local vault.";
const TOO_LARGE: &str = "The local vault exceeds the 256 MiB data limit.";

/// Holds the profile lock until the worker drops its unlocked session.
pub struct Vault {
    directory: PathBuf,
    salt: [u8; SALT_LEN],
    key: Zeroizing<[u8; 32]>,
    _lock: File,
}

impl Vault {
    /// Unlock the local profile, creating an authenticated empty record on first use.
    /// Passphrases require at least ten Unicode scalar values. Drop the
    /// zeroizing plaintext buffer as soon as the record is decoded.
    pub fn open(passphrase: &str) -> Result<(Self, Zeroizing<Vec<u8>>), String> {
        let dirs = ProjectDirs::from("", "", "Elsewire").ok_or(READ)?;
        if !dirs.data_local_dir().is_absolute() {
            return Err(READ.into());
        }
        Self::open_in(dirs.data_local_dir(), passphrase)
    }

    pub(crate) fn open_in(
        directory: &Path,
        passphrase: &str,
    ) -> Result<(Self, Zeroizing<Vec<u8>>), String> {
        if passphrase.chars().count() < 10 {
            return Err("Use at least 10 characters for the local passphrase.".into());
        }
        let lock = lock_directory(directory)?;
        // Earlier profiles marked initialization with one byte in vault.lock.
        // Never modify an existing lock as it could alias an unrelated file.
        let marker = directory.join("vault.ready");
        let initialized = regular_file(&marker)? || lock.metadata().map_err(|_| READ)?.len() != 0;
        let path = directory.join("vault.bin");
        let (salt, input) = if regular_file(&path)? {
            let mut file = File::open(&path).map_err(|_| READ)?;
            let overhead = MAGIC.len() + SALT_LEN + NONCE_LEN + CHACHA20_POLY1305.tag_len();
            if file.metadata().map_err(|_| READ)?.len() > (MAX_RECORD + overhead) as u64 {
                return Err(TOO_LARGE.into());
            }
            let mut magic = [0; MAGIC.len()];
            let mut salt = [0; SALT_LEN];
            file.read_exact(&mut magic).map_err(|_| CORRUPT)?;
            if &magic != MAGIC {
                return Err(CORRUPT.into());
            }
            file.read_exact(&mut salt).map_err(|_| CORRUPT)?;
            (salt, Some(file))
        } else {
            // A completed profile leaves a marker even if the snapshot goes missing.
            if initialized {
                return Err("The local vault is missing. Restore it before unlocking.".into());
            }
            (random()?, None)
        };

        let mut vault = Self {
            directory: directory.to_owned(),
            salt,
            key: derive_key(passphrase, &salt)?,
            _lock: lock,
        };
        let data = if let Some(file) = input {
            vault.decrypt(file)?
        } else {
            vault.save(Zeroizing::default())?;
            Zeroizing::new(Vec::new())
        };
        if !initialized {
            let mut options = OpenOptions::new();
            #[cfg(unix)]
            options.mode(0o600);
            options
                .write(true)
                .create_new(true)
                .open(marker)
                .and_then(|file| file.sync_all())
                .map_err(|_| SAVE)?;
            #[cfg(unix)]
            sync_directory(directory)?;
        }
        Ok((vault, data))
    }

    fn cipher(&self) -> Result<LessSafeKey, String> {
        let key = UnboundKey::new(&CHACHA20_POLY1305, self.key.as_ref()).map_err(|_| CRYPTO)?;
        Ok(LessSafeKey::new(key))
    }

    fn decrypt(&self, mut file: File) -> Result<Zeroizing<Vec<u8>>, String> {
        let mut nonce = [0; NONCE_LEN];
        file.read_exact(&mut nonce).map_err(|_| CORRUPT)?;
        let mut data = Zeroizing::new(Vec::new());
        let limit = MAX_RECORD + CHACHA20_POLY1305.tag_len();
        file.take(limit as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| READ)?;
        if data.len() > limit {
            return Err(TOO_LARGE.into());
        }
        let len = self
            .cipher()?
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(MAGIC),
                &mut data,
            )
            .map_err(|_| "Incorrect local passphrase or damaged vault.")?
            .len();
        data.truncate(len);
        Ok(data)
    }

    /// Commit before advancing the client. On failure, drop the vault and reopen
    /// because the replacement may already have succeeded before a sync failed.
    /// Consume the disposable snapshot so encryption needs no second copy.
    pub fn save(&mut self, mut ciphertext: Zeroizing<Vec<u8>>) -> Result<(), String> {
        if ciphertext.len() > MAX_RECORD {
            return Err(TOO_LARGE.into());
        }
        let nonce = random::<NONCE_LEN>()?;
        let tag = self
            .cipher()?
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(MAGIC),
                &mut ciphertext,
            )
            .map_err(|_| CRYPTO)?;
        let mut temp = NamedTempFile::new_in(&self.directory).map_err(|_| SAVE)?;
        for part in [&MAGIC[..], &self.salt, &nonce, &ciphertext, tag.as_ref()] {
            temp.write_all(part).map_err(|_| SAVE)?;
        }
        temp.as_file().sync_all().map_err(|_| SAVE)?;
        // A Unix lock survives renaming or unlinking its file. Stop a stale
        // writer if the profile was moved or restored while unlocked.
        #[cfg(unix)]
        {
            let held = self._lock.metadata().map_err(|_| SAVE)?;
            let current =
                fs::symlink_metadata(self.directory.join("vault.lock")).map_err(|_| SAVE)?;
            if (held.dev(), held.ino()) != (current.dev(), current.ino()) {
                return Err(SAVE.into());
            }
        }
        let _saved = temp
            .persist(self.directory.join("vault.bin"))
            .map_err(|_| SAVE)?;
        #[cfg(unix)]
        sync_directory(&self.directory)?;
        // Windows only flushes the file handle here. Directory durability
        // across sudden power loss still depends on the filesystem.
        #[cfg(windows)]
        _saved.sync_all().map_err(|_| SAVE)?;
        Ok(())
    }
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), String> {
    File::open(path)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| SAVE.into())
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).map_err(|_| CRYPTO)?;
    Ok(bytes)
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    // RFC 9106 section 4, second recommended Argon2id profile.
    let params = Params::new(65536, 3, 4, Some(32)).map_err(|_| CRYPTO)?;
    let mut blocks = Zeroizing::new(vec![Block::new(); params.block_count()]);
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into_with_memory(passphrase.as_bytes(), salt, key.as_mut(), &mut *blocks)
        .map_err(|_| CRYPTO)?;
    Ok(key)
}

// Distinguish a missing file from a dangling link or unreadable entry.
fn regular_file(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(READ.into()),
    }
}

fn lock_directory(directory: &Path) -> Result<File, String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder
        .recursive(true)
        .create(directory)
        .map_err(|_| READ)?;
    if !fs::symlink_metadata(directory).map_err(|_| READ)?.is_dir() {
        return Err(READ.into());
    }
    #[cfg(unix)]
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(|_| READ)?;

    // Lock a stable sibling. The vault itself changes identity at each commit.
    let path = directory.join("vault.lock");
    regular_file(&path)?;
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    #[cfg(windows)]
    options.share_mode(0);
    let busy = "Cannot lock the vault. Close other Elsewire windows and check permissions.";
    let file = options
        .read(true)
        .write(true)
        .create(true)
        .open(path)
        .map_err(|_| busy)?;
    file.try_lock().map_err(|_| busy)?;
    #[cfg(unix)]
    if file.metadata().map_err(|_| READ)?.nlink() != 1 {
        // Do not lock another file through an alias.
        return Err(READ.into());
    }
    Ok(file)
}

#[cfg(test)]
mod tests;
