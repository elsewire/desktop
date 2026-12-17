use super::*;
use tempfile::tempdir;

// Exactly ten Unicode scalar values.
const PASSPHRASE: &str = "🦊bluebird!";
const STATE: &[u8] = b"synthetic local account, outbox, and history";

#[test]
fn v1_profile_opens_across_implementations() {
    // Independent Python cryptography fixture. Salt 00..0f, nonce 10..1b.
    let bytes = b"EWVAULT\x01\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f\
                  \x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1b\
                  \xf1\x05\xa8\x9a\x3a\xb7\x13\x0b\x6d\x28\
                  \xbb\xba\xd9\xe5\xe6\xc7\xea\x9d\xbe\xc8\xe6\x3f\x38\xfa\xfe\xc7";
    let dir = tempdir().unwrap();
    let profile = dir.path().join("Профиль 1");
    fs::create_dir(&profile).unwrap();
    let path = profile.join("vault.bin");
    fs::write(&path, bytes).unwrap();
    assert_eq!(
        Vault::open_in(&profile, PASSPHRASE).unwrap().1.as_slice(),
        b"v1 profile"
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn a_displaced_writer_cannot_replace_the_active_profile() {
    let dir = tempdir().unwrap();
    let (mut old, _) = Vault::open_in(dir.path(), PASSPHRASE).unwrap();
    fs::rename(dir.path().join("vault.lock"), dir.path().join("old.lock")).unwrap();
    let (mut active, _) = Vault::open_in(dir.path(), PASSPHRASE).unwrap();
    active.save(STATE.to_vec().into()).unwrap();
    let path = dir.path().join("vault.bin");
    let committed = fs::read(&path).unwrap();
    assert!(old.save(b"stale".to_vec().into()).is_err());
    assert_eq!(fs::read(path).unwrap(), committed);
}

#[test]
fn first_open_commits_an_authenticated_empty_profile() {
    let dir = tempdir().unwrap();
    let profile = dir.path().join("elsewire");
    assert!(Vault::open_in(&profile, "🦊bluebird").is_err());
    assert!(!profile.exists());

    let (vault, state) = Vault::open_in(&profile, PASSPHRASE).unwrap();
    assert!(state.is_empty());
    drop(vault);
    let path = profile.join("vault.bin");
    let empty = fs::read(&path).unwrap();
    assert!(Vault::open_in(&profile, "another phrase").is_err());
    assert_eq!(fs::read(&path).unwrap(), empty);
    assert!(Vault::open_in(&profile, PASSPHRASE).unwrap().1.is_empty());

    fs::remove_file(&path).unwrap();
    assert!(Vault::open_in(&profile, PASSPHRASE).is_err());
    assert!(!path.exists());
}

#[test]
fn replacement_keeps_the_lock_and_uses_a_fresh_nonce() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("vault.bin");
    let (mut vault, _) = Vault::open_in(dir.path(), PASSPHRASE).unwrap();
    vault.save(STATE.to_vec().into()).unwrap();
    let first = fs::read(&path).unwrap();
    assert!(!first.windows(STATE.len()).any(|bytes| bytes == STATE));
    vault.save(STATE.to_vec().into()).unwrap();
    let second = fs::read(&path).unwrap();
    let offset = MAGIC.len() + SALT_LEN;
    assert_ne!(
        first[offset..offset + NONCE_LEN],
        second[offset..offset + NONCE_LEN]
    );
    assert!(Vault::open_in(dir.path(), PASSPHRASE).is_err());
    #[cfg(unix)]
    for (entry, mode) in [
        (dir.path(), 0o700),
        (path.as_path(), 0o600),
        (&dir.path().join("vault.lock"), 0o600),
        (&dir.path().join("vault.ready"), 0o600),
    ] {
        assert_eq!(
            fs::metadata(entry).unwrap().permissions().mode() & 0o777,
            mode
        );
    }
    drop(vault);

    let (mut vault, state) = Vault::open_in(dir.path(), PASSPHRASE).unwrap();
    assert_eq!(state.as_slice(), STATE);
    vault.save(Zeroizing::default()).unwrap();
    drop(vault);
    assert!(Vault::open_in(dir.path(), PASSPHRASE).unwrap().1.is_empty());
}

#[test]
fn damage_is_never_replaced_by_a_new_vault() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("vault.bin");
    let (mut vault, _) = Vault::open_in(dir.path(), PASSPHRASE).unwrap();
    vault.save(STATE.to_vec().into()).unwrap();
    drop(vault);
    let mut damaged = fs::read(&path).unwrap();
    *damaged.last_mut().unwrap() ^= 1;
    for bytes in [&damaged[..], &damaged[..5], &[]] {
        fs::write(&path, bytes).unwrap();
        assert!(Vault::open_in(dir.path(), PASSPHRASE).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn failed_replacement_removes_only_the_temporary_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("vault.bin");
    let backup = dir.path().join("backup");
    let (mut vault, _) = Vault::open_in(dir.path(), PASSPHRASE).unwrap();
    vault.save(STATE.to_vec().into()).unwrap();
    fs::rename(&path, &backup).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(vault.save(b"uncommitted".to_vec().into()).is_err());
    drop(vault);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
    assert!(Vault::open_in(dir.path(), PASSPHRASE).is_err());
    fs::remove_dir(&path).unwrap();
    fs::rename(&backup, &path).unwrap();
    assert_eq!(
        Vault::open_in(dir.path(), PASSPHRASE).unwrap().1.as_slice(),
        STATE
    );
}

#[cfg(windows)]
#[test]
fn sharing_violation_preserves_the_committed_record() {
    let dir = tempdir().unwrap();
    let (mut vault, _) = Vault::open_in(dir.path(), PASSPHRASE).unwrap();
    vault.save(STATE.to_vec().into()).unwrap();
    let reader = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.path().join("vault.bin"))
        .unwrap();
    assert!(vault.save(b"uncommitted".to_vec().into()).is_err());
    drop(reader);
    drop(vault);
    assert_eq!(
        Vault::open_in(dir.path(), PASSPHRASE).unwrap().1.as_slice(),
        STATE
    );
}

#[cfg(unix)]
#[test]
fn dangling_links_are_not_new_files() {
    use std::os::unix::fs::symlink;
    for name in ["vault.bin", "vault.lock", "vault.ready"] {
        let dir = tempdir().unwrap();
        let target = dir.path().join("missing");
        let link = dir.path().join(name);
        symlink(&target, &link).unwrap();
        assert!(Vault::open_in(dir.path(), PASSPHRASE).is_err());
        assert!(link.is_symlink());
        assert!(!target.exists());
    }
}

#[test]
fn initialization_cannot_change_another_file() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("unrelated");
    File::create(&target).unwrap();
    fs::hard_link(&target, dir.path().join("vault.lock")).unwrap();
    #[cfg(unix)]
    assert!(Vault::open_in(dir.path(), PASSPHRASE).is_err());
    #[cfg(windows)]
    drop(Vault::open_in(dir.path(), PASSPHRASE).unwrap());
    assert_eq!(fs::metadata(target).unwrap().len(), 0);
}

#[test]
fn legacy_lock_marker_still_guards_a_missing_snapshot() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("vault.lock"), [0]).unwrap();
    assert!(Vault::open_in(dir.path(), PASSPHRASE).is_err());
    assert!(!dir.path().join("vault.bin").exists());
}

#[test]
fn an_oversized_snapshot_is_rejected_before_decryption() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("vault.bin");
    let len = (MAX_RECORD + 1024) as u64;
    File::create(&path).unwrap().set_len(len).unwrap();
    assert_eq!(
        Vault::open_in(dir.path(), PASSPHRASE).err().as_deref(),
        Some(TOO_LARGE)
    );
    assert_eq!(fs::metadata(path).unwrap().len(), len);
}
