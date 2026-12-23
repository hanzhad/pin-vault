use std::io::{Read, Write};
use std::process::{Command, Stdio};

use zeroize::Zeroizing;

use crate::error::CoreError;

pub(crate) const MAX_OUTER_BLOB_BYTES: usize = 4 * 1024 * 1024;

/// Platform-specific outer encryption layer binding blobs to the local machine and user.
pub trait OuterLayer: Send + Sync {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError>;
    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError>;
    fn layer_name(&self) -> &'static str;
}

/// Default platform outer layer implementing SPEC §3.7 priority order.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultOuterLayer;

impl OuterLayer for DefaultOuterLayer {
    fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
        if let Some(exe) = custom_wrap_exe() {
            return run_custom_wrap(&exe, "wrap", data).map(|z| z.to_vec());
        }
        platform_wrap(data)
    }

    fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        if let Some(exe) = custom_wrap_exe() {
            return run_custom_wrap(&exe, "unwrap", data);
        }
        platform_unwrap(data)
    }

    fn layer_name(&self) -> &'static str {
        if custom_wrap_exe().is_some() {
            return "PIN_VAULT_WRAP";
        }
        #[cfg(target_os = "windows")]
        {
            "windows-dpapi"
        }
        #[cfg(target_os = "macos")]
        {
            "macos-keychain"
        }
        #[cfg(target_os = "linux")]
        {
            if crate::paths::is_wsl() {
                "wsl-dpapi"
            } else {
                "headless-linux"
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            "unsupported"
        }
    }
}

fn custom_wrap_exe() -> Option<String> {
    std::env::var("PIN_VAULT_WRAP")
        .ok()
        .filter(|s| !s.is_empty())
}

fn read_bounded_stdout(
    stdout: &mut impl Read,
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    let mut out = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new([0u8; 4096]);
    loop {
        match stdout.read(&mut chunk[..]) {
            Ok(0) => break,
            Ok(n) => {
                if out.len().saturating_add(n) > limit {
                    return Err(CoreError::OuterLayer(
                        "outer layer output exceeded safety limit".into(),
                    ));
                }
                out.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(CoreError::OuterLayer(format!(
                    "failed reading outer layer output: {e}"
                )))
            }
        }
    }
    Ok(out)
}

fn run_custom_wrap(exe: &str, op: &str, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    let mut cmd = Command::new(exe);
    cmd.arg(op)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::process::configure_no_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::OuterLayer(format!("failed to start PIN_VAULT_WRAP ({exe}): {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        if let Err(e) = stdin.write_all(data) {
            drop(stdin);
            let _ = child.wait();
            return Err(CoreError::OuterLayer(format!(
                "failed writing to PIN_VAULT_WRAP ({exe}): {e}"
            )));
        }
    }

    let mut out = Zeroizing::new(Vec::new());
    if let Some(mut stdout) = child.stdout.take() {
        match read_bounded_stdout(&mut stdout, MAX_OUTER_BLOB_BYTES) {
            Ok(bytes) => out = bytes,
            Err(err) => {
                let _ = child.wait();
                return Err(err);
            }
        }
    }

    let mut stderr_buf = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_end(&mut stderr_buf);
    }

    let status = child.wait().map_err(|e| {
        CoreError::OuterLayer(format!("failed waiting for PIN_VAULT_WRAP ({exe}): {e}"))
    })?;
    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr_buf);
        return Err(CoreError::OuterLayer(format!(
            "PIN_VAULT_WRAP ({exe} {op}) failed with status {}: {}",
            status.code().unwrap_or(-1),
            stderr_text.trim()
        )));
    }
    Ok(out)
}

#[cfg(target_os = "windows")]
fn platform_wrap(data: &[u8]) -> Result<Vec<u8>, CoreError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let len = u32::try_from(data.len())
        .map_err(|_| CoreError::OuterLayer("input exceeds DPAPI size limit".into()))?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err(CoreError::OuterLayer("Windows DPAPI CryptProtectData failed".into()));
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let result = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(target_os = "windows")]
fn platform_unwrap(data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    use zeroize::Zeroize;

    let len = u32::try_from(data.len())
        .map_err(|_| CoreError::OuterLayer("input exceeds DPAPI size limit".into()))?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: len,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err(CoreError::OuterLayer(
            "Windows DPAPI CryptUnprotectData failed".into(),
        ));
    }
    let slice =
        unsafe { std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize) };
    let result = Zeroizing::new(slice.to_vec());
    slice.zeroize();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(target_os = "linux")]
fn find_wsl_powershell() -> Option<std::path::PathBuf> {
    if let Ok(resolved) = crate::process::resolve_executable("powershell.exe") {
        return Some(resolved);
    }
    let fallback =
        std::path::PathBuf::from("/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe");
    if fallback.is_file() {
        Some(fallback)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn run_wsl_dpapi(op: &str, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    use base64::engine::general_purpose::STANDARD as B64_STANDARD;
    use base64::Engine;

    let ps = find_wsl_powershell().ok_or_else(|| {
        CoreError::OuterLayer("powershell.exe not reachable — is WSL interop enabled?".into())
    })?;

    let script = format!(
        "$ErrorActionPreference = \"Stop\"\n\
         Add-Type -AssemblyName System.Security\n\
         $in = [Convert]::FromBase64String([Console]::In.ReadToEnd().Trim())\n\
         $out = [Security.Cryptography.ProtectedData]::{op}($in, $null, \"CurrentUser\")\n\
         [Console]::Out.Write([Convert]::ToBase64String($out))"
    );

    let encoded_input = Zeroizing::new(B64_STANDARD.encode(data));
    let mut child = Command::new(&ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CoreError::OuterLayer(format!("failed to start powershell.exe: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(encoded_input.as_bytes())
            .map_err(|e| CoreError::OuterLayer(format!("failed writing to powershell.exe: {e}")))?;
    }

    let mut out_b64 = Zeroizing::new(Vec::new());
    if let Some(mut stdout) = child.stdout.take() {
        out_b64 = read_bounded_stdout(&mut stdout, MAX_OUTER_BLOB_BYTES * 2)?;
    }

    let mut stderr_buf = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_end(&mut stderr_buf);
    }

    let status = child
        .wait()
        .map_err(|e| CoreError::OuterLayer(format!("failed waiting for powershell.exe: {e}")))?;
    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr_buf);
        return Err(CoreError::OuterLayer(format!(
            "WSL DPAPI ({op}) failed: {}",
            stderr_text.trim()
        )));
    }

    let mut clean_b64 = Zeroizing::new(Vec::with_capacity(out_b64.len()));
    for &b in out_b64.iter() {
        if b != b'\r' && b != b'\n' {
            clean_b64.push(b);
        }
    }
    crate::memory::decode_base64_zeroizing(&clean_b64)
}

#[cfg(target_os = "linux")]
fn platform_wrap(data: &[u8]) -> Result<Vec<u8>, CoreError> {
    if crate::paths::is_wsl() {
        return run_wsl_dpapi("Protect", data).map(|z| z.to_vec());
    }
    Err(CoreError::OuterLayer(
        "no outer layer on this Linux system: set PIN_VAULT_WRAP to a wrapper executable (such as systemd-creds or secret-tool)".into(),
    ))
}

#[cfg(target_os = "linux")]
fn platform_unwrap(data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    if crate::paths::is_wsl() {
        return run_wsl_dpapi("Unprotect", data);
    }
    Err(CoreError::OuterLayer(
        "no outer layer on this Linux system: set PIN_VAULT_WRAP to a wrapper executable (such as systemd-creds or secret-tool)".into(),
    ))
}

#[cfg(target_os = "macos")]
mod macos_keychain {
    use std::ffi::CStr;

    use aes::Aes256;
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
    use pbkdf2::pbkdf2_hmac;
    use rand::rngs::OsRng;
    use rand::RngCore;
    use security_framework::os::macos::keychain::SecKeychain;
    use sha2::Sha256;
    use zeroize::Zeroizing;

    use crate::error::CoreError;

    const OPENSSL_SALTED_MAGIC: &[u8; 8] = b"Salted__";
    const KEYCHAIN_PBKDF2_ITER: u32 = 1000;
    const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
    const ERR_SEC_INTERACTION_NOT_ALLOWED: i32 = -25308;

    type Aes256CbcDec = cbc::Decryptor<Aes256>;
    type Aes256CbcEnc = cbc::Encryptor<Aes256>;

    fn encrypt_openssl_aes256_cbc_pbkdf2(
        plaintext: &[u8],
        password: &[u8],
        iterations: u32,
    ) -> Result<Vec<u8>, CoreError> {
        let mut salt = [0u8; 8];
        OsRng.fill_bytes(&mut salt);
        let mut key_iv = Zeroizing::new([0u8; 48]);
        pbkdf2_hmac::<Sha256>(password, &salt, iterations, key_iv.as_mut());
        let enc = Aes256CbcEnc::new_from_slices(&key_iv[0..32], &key_iv[32..48])
            .map_err(|_| CoreError::OuterLayer("invalid AES-256-CBC key/IV".into()))?;
        let padded_len = plaintext.len() + (16 - (plaintext.len() % 16));
        let mut out = Vec::with_capacity(16 + padded_len);
        out.extend_from_slice(OPENSSL_SALTED_MAGIC);
        out.extend_from_slice(&salt);
        out.resize(16 + padded_len, 0);
        out[16..16 + plaintext.len()].copy_from_slice(plaintext);
        let total_ct_len = enc
            .encrypt_padded_mut::<Pkcs7>(&mut out[16..], plaintext.len())
            .map_err(|_| CoreError::OuterLayer("AES-256-CBC encryption failed".into()))?
            .len();
        out.truncate(16 + total_ct_len);
        Ok(out)
    }

    fn decrypt_openssl_aes256_cbc_pbkdf2(
        blob: &[u8],
        password: &[u8],
        iterations: u32,
    ) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        if blob.len() < 32 || &blob[0..8] != OPENSSL_SALTED_MAGIC {
            return Err(CoreError::OuterLayer("invalid Keychain wrapped blob".into()));
        }
        let ciphertext = &blob[16..];
        if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
            return Err(CoreError::OuterLayer(
                "invalid AES-256-CBC ciphertext length".into(),
            ));
        }
        let mut key_iv = Zeroizing::new([0u8; 48]);
        pbkdf2_hmac::<Sha256>(password, &blob[8..16], iterations, key_iv.as_mut());
        let dec = Aes256CbcDec::new_from_slices(&key_iv[0..32], &key_iv[32..48])
            .map_err(|_| CoreError::OuterLayer("invalid AES-256-CBC key/IV".into()))?;
        let mut buf = Zeroizing::new(ciphertext.to_vec());
        let plain_len = dec
            .decrypt_padded_mut::<Pkcs7>(&mut buf)
            .map_err(|_| CoreError::OuterLayer("failed to unwrap blob with Keychain key".into()))?
            .len();
        buf.truncate(plain_len);
        Ok(buf)
    }

    fn current_account_name() -> Result<String, CoreError> {
        let uid = unsafe { libc::geteuid() };
        let pw = unsafe { libc::getpwuid(uid) };
        if pw.is_null() {
            return Err(CoreError::OuterLayer(
                "failed to resolve current account via getpwuid".into(),
            ));
        }
        let name_ptr = unsafe { (*pw).pw_name };
        if name_ptr.is_null() {
            return Err(CoreError::OuterLayer(
                "passwd entry missing account name".into(),
            ));
        }
        let account = unsafe { CStr::from_ptr(name_ptr) }
            .to_str()
            .map_err(|_| CoreError::OuterLayer("account name is not valid UTF-8".into()))?;
        Ok(account.to_string())
    }

    fn service_name() -> String {
        std::env::var("PIN_VAULT_KEYCHAIN_SERVICE")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "pin-vault".to_string())
    }

    fn map_keychain_err(err: security_framework::base::Error, context: &str) -> CoreError {
        let code = err.code();
        if code == ERR_SEC_INTERACTION_NOT_ALLOWED {
            return CoreError::OuterLayer(format!(
                "{context}: Keychain interaction is not allowed (errSecInteractionNotAllowed). \
                 Run `security unlock-keychain`, grant ACL access to this binary in Keychain Access, \
                 or set PIN_VAULT_WRAP"
            ));
        }
        CoreError::OuterLayer(format!("{context}: Keychain error {code} ({err})"))
    }

    fn find_key(kc: &SecKeychain, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, CoreError> {
        match kc.find_generic_password(service, account) {
            Ok((pass, _item)) => Ok(Some(Zeroizing::new(pass.as_ref().to_vec()))),
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            Err(err) => Err(map_keychain_err(err, "failed to read login Keychain item")),
        }
    }

    fn generate_hex_key() -> Zeroizing<Vec<u8>> {
        let mut raw = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(raw.as_mut());
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut hex = Zeroizing::new(Vec::with_capacity(64));
        for &b in raw.iter() {
            hex.push(HEX[(b >> 4) as usize]);
            hex.push(HEX[(b & 0x0f) as usize]);
        }
        hex
    }

    pub fn wrap(data: &[u8]) -> Result<Vec<u8>, CoreError> {
        let service = service_name();
        let account = current_account_name()?;
        let kc = SecKeychain::default()
            .map_err(|e| map_keychain_err(e, "failed to open default Keychain"))?;

        let key = if let Some(existing) = find_key(&kc, &service, &account)? {
            existing
        } else {
            let candidate = generate_hex_key();
            match kc.add_generic_password(&service, &account, &candidate) {
                Ok(_) => candidate,
                Err(err) if err.code() == ERR_SEC_DUPLICATE_ITEM => {
                    find_key(&kc, &service, &account)?.ok_or_else(|| {
                        CoreError::OuterLayer(
                            "Keychain item vanished after concurrent creation".into(),
                        )
                    })?
                }
                Err(err) => {
                    return Err(map_keychain_err(
                        err,
                        "could not store key in login Keychain — is it unlocked?",
                    ))
                }
            }
        };

        encrypt_openssl_aes256_cbc_pbkdf2(data, &key, KEYCHAIN_PBKDF2_ITER)
    }

    pub fn unwrap(data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
        let service = service_name();
        let account = current_account_name()?;
        let kc = SecKeychain::default()
            .map_err(|e| map_keychain_err(e, "failed to open default Keychain"))?;
        let key = find_key(&kc, &service, &account)?.ok_or_else(|| {
            CoreError::OuterLayer(
                "no key found in the login Keychain for pin-vault; a file wrapped with a missing key cannot be opened".into(),
            )
        })?;
        decrypt_openssl_aes256_cbc_pbkdf2(data, &key, KEYCHAIN_PBKDF2_ITER)
            .map_err(|_| CoreError::OuterLayer("failed to unwrap blob with Keychain key".into()))
    }
}

#[cfg(target_os = "macos")]
fn platform_wrap(data: &[u8]) -> Result<Vec<u8>, CoreError> {
    macos_keychain::wrap(data)
}

#[cfg(target_os = "macos")]
fn platform_unwrap(data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    macos_keychain::unwrap(data)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn platform_wrap(_data: &[u8]) -> Result<Vec<u8>, CoreError> {
    Err(CoreError::OuterLayer(
        "no outer layer on this platform: set PIN_VAULT_WRAP".into(),
    ))
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn platform_unwrap(_data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
    Err(CoreError::OuterLayer(
        "no outer layer on this platform: set PIN_VAULT_WRAP".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::error::ExitCode;

    struct XorMockOuter(u8);

    impl OuterLayer for XorMockOuter {
        fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, CoreError> {
            Ok(data.iter().map(|b| b ^ self.0).collect())
        }

        fn unwrap(&self, data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
            Ok(Zeroizing::new(data.iter().map(|b| b ^ self.0).collect()))
        }

        fn layer_name(&self) -> &'static str {
            "xor-mock"
        }
    }

    #[test]
    fn mock_outer_layer_roundtrip() {
        let layer = XorMockOuter(0x5A);
        let wrapped = layer.wrap(b"envelope").unwrap();
        assert_ne!(wrapped, b"envelope");
        let unwrapped = layer.unwrap(&wrapped).unwrap();
        assert_eq!(unwrapped.as_slice(), b"envelope");
    }

    #[cfg(unix)]
    #[test]
    fn custom_wrap_script_roundtrip_and_failure() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pv-outer-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wrapper = dir.join("wrap.sh");
        std::fs::write(
            &wrapper,
            "#!/bin/sh\ncase \"$1\" in\nwrap) cat ;;\nunwrap) cat ;;\n*) exit 2 ;;\nesac\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&wrapper).unwrap().permissions();
        perms.set_mode(0o700);
        std::fs::set_permissions(&wrapper, perms).unwrap();

        let wrapped = run_custom_wrap(wrapper.to_str().unwrap(), "wrap", b"hello").unwrap();
        assert_eq!(wrapped.as_slice(), b"hello");

        let err = run_custom_wrap(wrapper.to_str().unwrap(), "bad", b"hello").unwrap_err();
        assert_eq!(err.exit_code(), ExitCode::OuterLayer);

        let missing = run_custom_wrap("/nonexistent/wrap.sh", "wrap", b"hello").unwrap_err();
        assert_eq!(missing.exit_code(), ExitCode::OuterLayer);

        let _ = std::fs::remove_dir_all(dir);
    }
}
