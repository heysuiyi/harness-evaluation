use crate::{AppError, AppState, Result, id};
use serde_json::{Value, json};
use std::io::Write;
fn storage_error() -> AppError {
    AppError::bad("credential_storage", "无法读取或保存受保护密钥")
}
pub(crate) fn input_key(body: &Value) -> Result<Option<String>> {
    if let Some(value) = body.get("api_key") {
        if body.get("secret_env").is_some_and(|v| !v.is_null()) {
            return Err(AppError::bad(
                "ambiguous_credentials",
                "密钥与环境变量不能同时设置",
            ));
        }
        let key = value
            .as_str()
            .filter(|s| {
                !s.trim().is_empty()
                    && s.len() <= 8192
                    && s.bytes().all(|b| (33..=126).contains(&b))
            })
            .ok_or_else(|| AppError::bad("invalid_api_key", "API 密钥无效"))?;
        return Ok(Some(key.to_owned()));
    }
    Ok(None)
}
impl AppState {
    pub(crate) fn save_model_key(&self, endpoint: &str, key: &str) -> Result<String> {
        let directory = self.data_dir.join(".credentials");
        std::fs::create_dir_all(&directory).map_err(|_| storage_error())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
                .map_err(|_| storage_error())?;
        }
        let reference = id();
        let bytes = protect(
            json!({"endpoint":endpoint,"key":key})
                .to_string()
                .as_bytes(),
        )?;
        let mut file = tempfile::NamedTempFile::new_in(&directory).map_err(|_| storage_error())?;
        file.write_all(&bytes).map_err(|_| storage_error())?;
        file.as_file().sync_all().map_err(|_| storage_error())?;
        file.persist_noclobber(directory.join(format!("model-{reference}")))
            .map_err(|_| storage_error())?;
        Ok(reference)
    }
    pub(crate) fn model_key(&self, connector: &Value) -> Result<Option<String>> {
        if let Some(reference) = connector["secret_ref"].as_str() {
            if reference.is_empty()
                || !reference
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                return Err(storage_error());
            }
            let bytes = std::fs::read(
                self.data_dir
                    .join(".credentials")
                    .join(format!("model-{reference}")),
            )
            .map_err(|_| storage_error())?;
            let value: Value =
                serde_json::from_slice(&unprotect(&bytes)?).map_err(|_| storage_error())?;
            if value["endpoint"] != connector["endpoint"] {
                return Err(storage_error());
            }
            return value["key"]
                .as_str()
                .map(|s| Some(s.to_owned()))
                .ok_or_else(storage_error);
        }
        if let Some(env) = connector["secret_env"].as_str() {
            return std::env::var(env)
                .ok()
                .filter(|s| !s.is_empty())
                .map(Some)
                .ok_or_else(|| AppError::bad("missing_secret", "后端密钥环境变量未配置"));
        }
        Ok(None)
    }
}

#[cfg(windows)]
pub(crate) fn protect(bytes: &[u8]) -> Result<Vec<u8>> {
    dpapi(bytes, false)
}
#[cfg(windows)]
pub(crate) fn unprotect(bytes: &[u8]) -> Result<Vec<u8>> {
    dpapi(bytes, true)
}

#[cfg(windows)]
fn dpapi(bytes: &[u8], decrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    if bytes.len() > u32::MAX as usize {
        return Err(storage_error());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // DPAPI uses the current Windows user, with no UI and no machine-wide decryption flag.
    let success = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if success == 0 {
        return Err(storage_error());
    }
    let result =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Ok(result)
}

#[cfg(unix)]
pub(crate) fn protect(bytes: &[u8]) -> Result<Vec<u8>> {
    Ok(bytes.to_vec())
}
#[cfg(unix)]
pub(crate) fn unprotect(bytes: &[u8]) -> Result<Vec<u8>> {
    Ok(bytes.to_vec())
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn protect(_: &[u8]) -> Result<Vec<u8>> {
    Err(storage_error())
}
#[cfg(not(any(unix, windows)))]
pub(crate) fn unprotect(_: &[u8]) -> Result<Vec<u8>> {
    Err(storage_error())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn saved_key_survives_reopen_and_is_bound_to_endpoint() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(dir.path()).await.unwrap();
        let reference = state
            .save_model_key(
                "https://example.com/chat/completions",
                "test-persistent-key",
            )
            .unwrap();
        drop(state);
        let state = AppState::open(dir.path()).await.unwrap();
        let mut connector =
            json!({"endpoint":"https://example.com/chat/completions","secret_ref":reference});
        assert_eq!(
            state.model_key(&connector).unwrap().as_deref(),
            Some("test-persistent-key")
        );
        connector["endpoint"] = json!("https://other.example/chat/completions");
        assert!(state.model_key(&connector).is_err());
        connector["secret_ref"] = json!("../other");
        assert!(state.model_key(&connector).is_err());
    }
}
