//! Password-protected configuration snapshots. All endpoints are admin-only.
use super::*;
use crate::{
    Error, auth, internal,
    store::backup::{MAX_BYTES, Report, Snapshot, TOO_LARGE},
};
use axum::{body::to_bytes, extract::Request, http::header};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{aead, pbkdf2};
use serde::{Serialize, de::DeserializeOwned};
use std::num::NonZeroU32;
use tokio::sync::OwnedSemaphorePermit;

const MAX_UPLOAD: usize = 6 * 1024 * 1024;
const ITERATIONS: u32 = 600_000;
const FORMAT: &str = "gateway-config";
const CIPHER: &str = "AES-256-GCM";
const KDF: &str = "PBKDF2-HMAC-SHA256";
const INVALID: Error = Error(StatusCode::BAD_REQUEST, "备份口令不正确或文件已损坏");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    passphrase: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restore {
    passphrase: String,
    backup: Envelope,
    confirm: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    format: String,
    version: u8,
    cipher: String,
    kdf: String,
    iterations: u32,
    salt: String,
    nonce: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    header: Header,
    ciphertext: String,
}

fn validate(passphrase: &str) -> Result<()> {
    if passphrase.len() > 1024 || passphrase.chars().count() < 12 || passphrase.trim().is_empty() {
        return Err(invalid("备份口令至少 12 个字符且最多 1024 字节"));
    }
    Ok(())
}

fn derive(passphrase: &str, salt: &[u8; 16]) -> Result<aead::LessSafeKey> {
    let mut raw = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(ITERATIONS).unwrap(),
        salt,
        passphrase.as_bytes(),
        &mut raw,
    );
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, &raw);
    raw.fill(0);
    key.map(aead::LessSafeKey::new)
        .map_err(|_| internal("无法初始化备份加密"))
}

fn bytes<const N: usize>(text: &str) -> Result<[u8; N]> {
    if text.len() != N.div_ceil(3) * 4 {
        return Err(INVALID);
    }
    STANDARD
        .decode(text)
        .map_err(|_| INVALID)?
        .try_into()
        .map_err(|_| INVALID)
}

impl Header {
    fn aad(&self) -> Result<aead::Aad<Vec<u8>>> {
        serde_json::to_vec(self)
            .map(aead::Aad::from)
            .map_err(|_| internal("无法处理备份头"))
    }
}

impl Envelope {
    pub fn seal(passphrase: &str, snapshot: &Snapshot) -> Result<Self> {
        validate(passphrase)?;
        let mut body = serde_json::to_vec(snapshot).map_err(|_| internal("无法导出配置"))?;
        if body.len() > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        // Generate a fresh key and nonce for every export, even with the same password.
        let mut salt = [0u8; 16];
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut salt)
            .and_then(|_| getrandom::fill(&mut nonce))
            .map_err(|_| internal("随机数生成失败"))?;
        let header = Header {
            format: FORMAT.into(),
            version: 1,
            cipher: CIPHER.into(),
            kdf: KDF.into(),
            iterations: ITERATIONS,
            salt: STANDARD.encode(salt),
            nonce: STANDARD.encode(nonce),
        };
        let key = derive(passphrase, &salt)?;
        key.seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            header.aad()?,
            &mut body,
        )
        .map_err(|_| internal("无法加密配置"))?;
        Ok(Self {
            header,
            ciphertext: STANDARD.encode(body),
        })
    }

    pub fn open(self, passphrase: &str) -> Result<(Snapshot, String)> {
        validate(passphrase)?;
        let header = self.header;
        if header.format != FORMAT
            || header.version != 1
            || header.cipher != CIPHER
            || header.kdf != KDF
            || header.iterations != ITERATIONS
        {
            return Err(invalid("不支持此备份格式、版本或加密参数"));
        }
        let salt = bytes(&header.salt)?;
        let nonce = bytes(&header.nonce)?;
        let cap = MAX_BYTES + aead::AES_256_GCM.tag_len();
        if self.ciphertext.len() > cap.div_ceil(3) * 4 {
            return Err(TOO_LARGE);
        }
        let mut buf = STANDARD.decode(&self.ciphertext).map_err(|_| INVALID)?;
        if buf.len() > cap {
            return Err(TOO_LARGE);
        }
        let key = derive(passphrase, &salt)?;
        let data = key
            .open_in_place(
                aead::Nonce::assume_unique_for_key(nonce),
                header.aad()?,
                &mut buf,
            )
            .map_err(|_| INVALID)?;
        let snapshot = serde_json::from_slice(data).map_err(|_| invalid("备份配置结构错误"));
        buf.fill(0);
        Ok((snapshot?, auth::digest(&self.ciphertext)))
    }
}

// Do not propagate decoder errors containing submitted passwords or file bytes.
// The normal API limit remains in force for every other route.
async fn parse<T: DeserializeOwned>(request: Request, limit: usize) -> Result<T> {
    let mime = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or("")
        .trim();
    if !mime.eq_ignore_ascii_case("application/json") {
        return Err(Error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "请使用 JSON 请求体",
        ));
    }
    let data = to_bytes(request.into_body(), limit)
        .await
        .map_err(|_| TOO_LARGE)?;
    serde_json::from_slice(&data).map_err(|_| invalid("备份请求或文件格式错误"))
}

fn slot(app: &Shared) -> Result<OwnedSemaphorePermit> {
    app.backup_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error(StatusCode::TOO_MANY_REQUESTS, "备份任务繁忙，请稍后重试"))
}

async fn blocking<T: Send + 'static>(
    permit: OwnedSemaphorePermit,
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || {
        // Keep admission charged if the HTTP caller disconnects during the KDF.
        let _permit = permit;
        job()
    })
    .await
    .map_err(|_| internal("无法处理备份任务"))?
}

pub async fn export(State(app): State<Shared>, request: Request) -> Result<Json<Envelope>> {
    let Export { passphrase } = parse(request, 4096).await?;
    validate(&passphrase)?;
    let permit = slot(&app)?;
    let snapshot = app.db.snapshot().await?;
    let envelope = blocking(permit, move || Envelope::seal(&passphrase, &snapshot)).await?;
    Ok(Json(envelope))
}

async fn process(app: Shared, request: Request, commit: bool) -> Result<Json<Report>> {
    let Restore {
        passphrase,
        backup,
        confirm,
    } = parse(request, MAX_UPLOAD).await?;
    if commit != confirm.is_some() || confirm.as_ref().is_some_and(|v| v.len() != 64) {
        return Err(invalid("请先预览备份，再确认导入"));
    }
    let (snapshot, fingerprint) = blocking(slot(&app)?, move || backup.open(&passphrase)).await?;
    let report = app
        .db
        .restore_config(snapshot, fingerprint, confirm, app.local_hooks)
        .await?;
    if commit {
        app.runtime.changed();
    }
    Ok(Json(report))
}

pub async fn preview(State(app): State<Shared>, request: Request) -> Result<Json<Report>> {
    process(app, request, false).await
}

pub async fn restore(State(app): State<Shared>, request: Request) -> Result<Json<Report>> {
    process(app, request, true).await
}
