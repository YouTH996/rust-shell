use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{io, ptr};
use windows_sys::Win32::{
    Foundation::ERROR_NOT_FOUND,
    Security::Credentials::{
        CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    },
};
use zeroize::{Zeroize, Zeroizing};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Account {
    pub host: String,
    pub port: u16,
    pub user: String,
    password_id: Option<String>,
}

// Windows credential names are case-insensitive. Encode the case-sensitive SSH
// username as bytes, and scope every lookup to this app, profile and endpoint.
pub(crate) struct Slot(Vec<u16>);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

impl Account {
    pub(crate) fn slot(&self) -> Result<Option<Slot>> {
        let Some(id) = self.password_id.as_deref() else {
            return Ok(None);
        };
        ensure!(
            id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
            "密码标识无效"
        );
        ensure!(
            !self.host.is_empty()
                && self.host.len() <= 1024
                && self.port > 0
                && !self.user.is_empty()
                && self.user.len() <= 512
                && !self.user.contains('\0'),
            "连接信息无效"
        );
        #[cfg(not(test))]
        let prefix = "RustShell:ssh".to_owned();
        #[cfg(test)]
        let prefix = format!("RustShell:test:{}", std::process::id());
        let name = format!(
            "{prefix}:{id}:{}:{:02x?}:{:02x?}",
            self.port,
            self.host.to_ascii_lowercase().as_bytes(),
            self.user.as_bytes()
        );
        Ok(Some(Slot(wide(&name))))
    }
    pub(crate) fn forget(&self) -> Result<()> {
        self.slot()?.context("未指定已保存的密码")?.delete()
    }
}

impl Slot {
    pub(crate) fn read(&self) -> Result<Option<Zeroizing<String>>> {
        let mut raw = ptr::null_mut();
        // SAFETY: the name is NUL-terminated and the out pointer lives for the call.
        if unsafe { CredReadW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
                return Ok(None);
            }
            return Err(err).context("无法读取 Windows 凭据，请手动输入密码");
        }
        // SAFETY: a successful CredReadW owns one allocation including the blob.
        // Keep the borrowed slice inside the allocation's lifetime, even on errors.
        let password = unsafe {
            let cred = &*raw;
            let size = cred.CredentialBlobSize as usize;
            let result = if cred.CredentialBlob.is_null() || size == 0 {
                None
            } else {
                let bytes = std::slice::from_raw_parts_mut(cred.CredentialBlob, size);
                let text = std::str::from_utf8(bytes)
                    .ok()
                    .map(|s| Zeroizing::new(s.to_owned()));
                bytes.zeroize();
                text
            };
            CredFree(raw.cast());
            result
        };
        Ok(password)
    }
    pub(crate) fn write(&self, user: &str, password: &str) -> Result<()> {
        ensure!(
            !password.is_empty() && password.len() <= CRED_MAX_CREDENTIAL_BLOB_SIZE as usize,
            "密码长度超出 Windows 凭据限制"
        );
        let mut bytes = Zeroizing::new(password.as_bytes().to_vec());
        let mut user = wide(user);
        #[cfg(not(test))]
        let persist = windows_sys::Win32::Security::Credentials::CRED_PERSIST_LOCAL_MACHINE;
        #[cfg(test)]
        let persist = windows_sys::Win32::Security::Credentials::CRED_PERSIST_SESSION;
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: self.0.as_ptr().cast_mut(),
            UserName: user.as_mut_ptr(),
            CredentialBlob: bytes.as_mut_ptr(),
            CredentialBlobSize: bytes.len() as u32,
            Persist: persist,
            ..Default::default()
        };
        // SAFETY: all buffers are live for this synchronous input-only call.
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err(io::Error::last_os_error()).context("无法写入 Windows 凭据管理器");
        }
        Ok(())
    }
    fn delete(&self) -> Result<()> {
        // SAFETY: the only target is the NUL-terminated, app-scoped name above.
        if unsafe { CredDeleteW(self.0.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_NOT_FOUND as i32) {
                return Err(err).context("无法清除已保存的密码");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_is_opt_in_and_bound_to_account() -> Result<()> {
        let mut a: Account =
            serde_json::from_str(r#"{"host":"example.test","port":22,"user":"Test"}"#)?;
        assert!(a.slot()?.is_none());
        a.password_id = Some("invalid".into());
        assert!(a.slot().is_err());
        a.password_id = Some(format!("{:032x}", rand::random::<u128>()));
        let original = a.slot()?.unwrap().0;
        a.host = "EXAMPLE.TEST".into();
        assert_eq!(original, a.slot()?.unwrap().0);
        a.user = "test".into();
        assert_ne!(original, a.slot()?.unwrap().0);
        a.user = "Test".into();
        a.port = 2222;
        assert_ne!(original, a.slot()?.unwrap().0);
        a.port = 22;
        a.host = "other.test".into();
        assert_ne!(original, a.slot()?.unwrap().0);
        Ok(())
    }
    #[test]
    fn temporary_windows_credential_round_trip() -> Result<()> {
        let account = Account {
            host: "example.test".into(),
            port: 22,
            user: "tester".into(),
            password_id: Some(format!("{:032x}", rand::random::<u128>())),
        };
        let slot = account.slot()?.unwrap();
        assert!(slot.read()?.is_none());
        slot.write(&account.user, "临时样例 🐚")?;
        let result = slot.read();
        account.forget()?;
        assert_eq!(result?.unwrap().as_str(), "临时样例 🐚");
        assert!(slot.read()?.is_none());
        account.forget()?;
        Ok(())
    }
}
