//! Protege segredos em disco com a DPAPI: só o mesmo usuário do Windows consegue ler.

use crate::t;
use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use std::{fs::File, io::Write, path::Path};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

const PREFIX: &str = "dpapi:";

pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
    run(data, true)
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    run(data, false).context(t!("não foi possível abrir um segredo salvo por outro usuário do Windows"))
}

pub fn protect_str(text: &str) -> Result<String> {
    if text.is_empty() {
        return Ok(String::new());
    }
    Ok(format!("{PREFIX}{}", B64.encode(protect(text.as_bytes())?)))
}

pub fn unprotect_str(text: &str) -> Result<String> {
    match text.strip_prefix(PREFIX) {
        Some(b64) => Ok(String::from_utf8(unprotect(&B64.decode(b64)?)?)?),
        None => Ok(text.to_string()),
    }
}

pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    unprotect(&std::fs::read(path)?)
}

pub fn write_file(path: &Path, data: &[u8]) -> Result<()> {
    replace(path, &protect(data)?)
}

/// Grava ao lado e troca: uma queda no meio não perde a cópia anterior.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn run(data: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| anyhow!(t!("segredo grande demais")))?,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` aponta para `data`, viva durante a chamada; `out` é alocado pela API e liberado abaixo.
    unsafe {
        if encrypt {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ida_e_volta() {
        let s = super::protect_str("senha çã 123").unwrap();
        assert!(s.starts_with("dpapi:") && !s.contains("senha"));
        assert_eq!(super::unprotect_str(&s).unwrap(), "senha çã 123");
        assert_eq!(super::protect_str("").unwrap(), "");
    }
}
