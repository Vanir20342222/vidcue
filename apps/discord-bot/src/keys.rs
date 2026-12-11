//! `dcbot gen-key`: the 32-byte master key (`secret.key`) that later seals stored tokens.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, ensure};
use data_encoding::BASE64;
use rand::RngCore;
use rand::rngs::OsRng;

pub const KEY_LEN: usize = 32;

/// 32 random bytes from the OS, standard base64 (44 characters, no newline).
pub fn generate() -> String {
    let mut bytes = [0u8; KEY_LEN];
    OsRng.fill_bytes(&mut bytes);
    BASE64.encode(&bytes)
}

/// Decodes and checks a stored key (surrounding whitespace allowed).
pub fn decode(text: &str) -> anyhow::Result<[u8; KEY_LEN]> {
    let bytes = BASE64
        .decode(text.trim().as_bytes())
        .context("secret.key must be standard base64 (from `dcbot gen-key`)")?;
    let key: [u8; KEY_LEN] = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("secret.key must decode to {KEY_LEN} bytes"))?;
    ensure!(key != [0; KEY_LEN], "secret.key must not be all zero");
    Ok(key)
}

/// Writes a new key to `path` with mode 0600. Never overwrites an existing file: losing
/// the old key would make sealed tokens unreadable. The key is written and synced to a
/// temporary file first and then hard-linked into place, so a failed write never leaves an
/// empty or truncated `secret.key` behind.
pub fn write_new(path: &Path) -> anyhow::Result<()> {
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let name = path
        .file_name()
        .with_context(|| format!("{} is not a file path", path.display()))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".tmp.{}", std::process::id()));
    let tmp = dir.join(tmp_name);

    let result = write_tmp(&tmp).and_then(|()| publish(&tmp, path));
    let _ = std::fs::remove_file(&tmp);
    result?;
    #[cfg(unix)]
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .with_context(|| format!("sync directory {}", dir.display()))?;
    Ok(())
}

fn write_tmp(tmp: &Path) -> anyhow::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(tmp)
        .with_context(|| format!("create {}", tmp.display()))?;
    writeln!(file, "{}", generate()).with_context(|| format!("write {}", tmp.display()))?;
    file.sync_all()
        .with_context(|| format!("sync {}", tmp.display()))
}

/// `hard_link` fails with `AlreadyExists` instead of replacing the target.
fn publish(tmp: &Path, path: &Path) -> anyhow::Result<()> {
    std::fs::hard_link(tmp, path)
        .with_context(|| format!("create {} (it must not exist yet)", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_keys_are_32_random_bytes() {
        let a = generate();
        assert_eq!(a.len(), 44);
        assert_eq!(decode(&a).unwrap().len(), KEY_LEN);
        assert_ne!(a, generate());
    }

    #[test]
    fn decode_rejects_wrong_lengths_and_garbage() {
        assert!(decode(&BASE64.encode(&[7u8; 16])).is_err());
        assert!(decode(&BASE64.encode(&[0u8; 32])).is_err());
        assert!(decode("not base64!").is_err());
        assert!(decode(&format!("  {}\n", BASE64.encode(&[7u8; 32]))).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn written_key_is_owner_only_and_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.key");
        write_new(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n'));
        decode(&text).unwrap();
        let err = write_new(&path).unwrap_err();
        assert!(format!("{err:#}").contains("must not exist yet"), "{err:#}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        // Neither run leaves its temporary file behind.
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("secret.key")]);
    }

    #[test]
    fn an_existing_empty_file_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.key");
        std::fs::write(&path, "").unwrap();
        assert!(write_new(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    }
}
