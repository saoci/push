//! A missing key must never cause us to overwrite previously encrypted data.
//! The administrator's token can be changed independently of the DNS vault.
use super::Credentials;
use crate::{
    Error, Result, internal,
    store::dns::{Account, ZoneRow},
};
use axum::http::StatusCode;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::OpenOptions,
    io::{ErrorKind, Read, Write},
    path::Path,
};

pub const KEY_ERROR: Error = Error(
    StatusCode::SERVICE_UNAVAILABLE,
    "无法读取 DNS 凭据，请检查 DATA_DIR/dns.key 的权限或恢复匹配的密钥",
);
const SNAPSHOT_ERROR: Error = Error(
    StatusCode::SERVICE_UNAVAILABLE,
    "无法读取 DNS 快照，请核对数据库与密钥",
);
const VERSION: u8 = 1;
const KEY_LEN: usize = 32;

pub(super) struct Key(LessSafeKey);

impl Key {
    pub fn load(path: &Path, allow_create: bool) -> Result<Self> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .mode(0o600);
        }
        let mut bytes = [0u8; KEY_LEN];
        match options.open(path) {
            Ok(mut file) => {
                let meta = file.metadata().map_err(|_| KEY_ERROR)?;
                if !meta.is_file() || meta.len() != KEY_LEN as u64 {
                    return Err(KEY_ERROR);
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
                        return Err(KEY_ERROR);
                    }
                }
                file.read_exact(&mut bytes).map_err(|_| KEY_ERROR)?;
            }
            Err(e) if allow_create && e.kind() == ErrorKind::NotFound => {
                getrandom::fill(&mut bytes).map_err(|_| KEY_ERROR)?;
                let mut file = options
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|_| KEY_ERROR)?;
                file.write_all(&bytes)
                    .and_then(|()| file.sync_all())
                    .map_err(|_| KEY_ERROR)?;
            }
            Err(_) => return Err(KEY_ERROR),
        }
        let key = UnboundKey::new(&AES_256_GCM, &bytes).map_err(|_| KEY_ERROR)?;
        Ok(Self(LessSafeKey::new(key)))
    }

    fn seal(&self, label: String, data: &impl Serialize) -> Result<Vec<u8>> {
        let mut body = serde_json::to_vec(data).map_err(|_| internal("无法保存 DNS 数据"))?;
        if body.len() > 32 * 1024 * 1024 {
            return Err(crate::invalid("DNS 快照超过 32 MiB"));
        }
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|_| KEY_ERROR)?;
        self.0
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(label.as_bytes()),
                &mut body,
            )
            .map_err(|_| KEY_ERROR)?;
        let mut blob = Vec::with_capacity(1 + NONCE_LEN + body.len());
        blob.push(VERSION);
        blob.extend_from_slice(&nonce);
        blob.extend_from_slice(&body);
        Ok(blob)
    }

    fn open<T: DeserializeOwned>(&self, label: String, blob: &[u8]) -> Option<T> {
        if blob.first() != Some(&VERSION) {
            return None;
        }
        let (iv, ciphertext) = blob[1..].split_at_checked(NONCE_LEN)?;
        let mut buf = ciphertext.to_vec();
        let data = self
            .0
            .open_in_place(
                Nonce::try_assume_unique_for_key(iv).ok()?,
                Aad::from(label.as_bytes()),
                &mut buf,
            )
            .ok()?;
        serde_json::from_slice(data).ok()
    }

    pub fn credentials(&self, account: &Account) -> Result<Credentials> {
        self.open(
            account_label(account.id, &account.provider),
            &account.secret,
        )
        .ok_or(KEY_ERROR)
    }

    pub fn seal_credentials(
        &self,
        id: i64,
        provider: &str,
        config: &Credentials,
    ) -> Result<Vec<u8>> {
        self.seal(account_label(id, provider), config)
    }

    pub fn snapshot<T: DeserializeOwned>(&self, zone: &ZoneRow, buf: &[u8]) -> Result<T> {
        self.open(snapshot_label(zone), buf).ok_or(SNAPSHOT_ERROR)
    }

    pub fn seal_snapshot(&self, zone: &ZoneRow, data: &impl Serialize) -> Result<Vec<u8>> {
        self.seal(snapshot_label(zone), data)
    }
}

fn account_label(id: i64, provider: &str) -> String {
    format!("gateway:dns:1:account:{id}:{provider}")
}

fn snapshot_label(zone: &ZoneRow) -> String {
    format!(
        "gateway:dns:1:zone:{}:{}:{}:{}",
        zone.account_id, zone.id, zone.name, zone.remote_id
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn ciphertext_is_bound_to_the_key_purpose_and_owner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dns.key");
        assert!(Key::load(&path, false).is_err());
        assert!(!path.exists());
        let key = Key::load(&path, true).unwrap();
        let data = vec!["private-txt", "second"];
        let label = account_label(1, "cloudflare");
        let mut sealed = key.seal(label.clone(), &data).unwrap();
        assert_ne!(sealed, key.seal(label.clone(), &data).unwrap());
        assert!(!sealed.windows(11).any(|w| w == b"private-txt"));
        let reopened = Key::load(&path, false).unwrap();
        let decoded = |s, blob: &[u8]| reopened.open::<Vec<String>>(s, blob);
        assert_eq!(decoded(label.clone(), &sealed).unwrap(), data);
        assert!(decoded(account_label(2, "cloudflare"), &sealed).is_none());
        assert!(decoded(account_label(1, "other"), &sealed).is_none());
        assert!(decoded("gateway:dns:1:zone:1:1:example.org:1".into(), &sealed).is_none());
        let wrong = Key::load(&dir.path().join("wrong"), true).unwrap();
        assert!(wrong.open::<Vec<String>>(label.clone(), &sealed).is_none());
        for i in 0..sealed.len() {
            assert!(decoded(label.clone(), &sealed[..i]).is_none());
        }
        sealed[17] ^= 1;
        assert!(decoded(label, &sealed).is_none());
        fs::write(&path, b"malformed").unwrap();
        assert!(Key::load(&path, true).is_err());
        assert_eq!(fs::read(path).unwrap(), b"malformed");
    }

    #[cfg(unix)]
    #[test]
    fn only_private_unshared_regular_files_are_accepted() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dns.key");
        Key::load(&path, true).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let link = dir.path().join("link");
        symlink(&path, &link).unwrap();
        assert!(Key::load(&link, true).is_err());
        fs::hard_link(&path, dir.path().join("other")).unwrap();
        assert!(Key::load(&path, true).is_err());
        let shared = dir.path().join("shared");
        Key::load(&shared, true).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Key::load(&shared, true).is_err());
    }
}
