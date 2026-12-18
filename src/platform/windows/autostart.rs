use anyhow::{Result, bail, ensure};
use std::{env, ffi::OsStr, os::windows::ffi::OsStrExt, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW,
    },
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "Omawall";

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn command_line() -> Result<String> {
    let exe = env::current_exe()?;
    Ok(format!("\"{}\" run", exe.display()))
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: self.0 is an open HKEY acquired from RegOpenKeyExW/RegCreateKeyExW.
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
}

pub fn enable() -> Result<String> {
    let cmd = command_line()?;
    let subkey = to_wide(RUN_SUBKEY);
    let name = to_wide(VALUE_NAME);
    let wide_cmd = to_wide(&cmd);
    let byte_len = std::mem::size_of_val(wide_cmd.as_slice()) as u32;

    let mut hkey: HKEY = null_mut();
    // SAFETY: subkey is NUL-terminated UTF-16; hkey is a valid stack out-pointer.
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null_mut(),
            &mut hkey,
            null_mut(),
        )
    };
    ensure!(rc == ERROR_SUCCESS, "RegCreateKeyExW failed: {rc}");
    let key = RegKey(hkey);

    // SAFETY: key.0 is open with KEY_SET_VALUE; name and wide_cmd are NUL-terminated UTF-16.
    let rc = unsafe {
        RegSetValueExW(
            key.0,
            name.as_ptr(),
            0,
            REG_SZ,
            wide_cmd.as_ptr().cast::<u8>(),
            byte_len,
        )
    };
    ensure!(rc == ERROR_SUCCESS, "RegSetValueExW failed: {rc}");
    Ok(format!(
        "autostart enabled via HKCU\\{RUN_SUBKEY}\\{VALUE_NAME} ({cmd})"
    ))
}

pub fn disable() -> Result<String> {
    let subkey = to_wide(RUN_SUBKEY);
    let name = to_wide(VALUE_NAME);
    let mut hkey: HKEY = null_mut();
    // SAFETY: subkey is NUL-terminated UTF-16; hkey is a valid stack out-pointer.
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok("autostart already disabled".into());
    }
    ensure!(rc == ERROR_SUCCESS, "RegOpenKeyExW failed: {rc}");
    let key = RegKey(hkey);

    // SAFETY: key.0 is open with KEY_SET_VALUE; name is NUL-terminated UTF-16.
    let rc = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
    if rc == ERROR_FILE_NOT_FOUND {
        return Ok("autostart already disabled".into());
    }
    if rc != ERROR_SUCCESS {
        bail!("RegDeleteValueW failed: {rc}");
    }
    Ok(format!(
        "autostart disabled (removed HKCU\\{RUN_SUBKEY}\\{VALUE_NAME})"
    ))
}

pub fn status() -> String {
    let subkey = to_wide(RUN_SUBKEY);
    let name = to_wide(VALUE_NAME);
    let mut hkey: HKEY = null_mut();
    // SAFETY: subkey is NUL-terminated UTF-16; hkey is a valid stack out-pointer.
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if rc != ERROR_SUCCESS {
        return "enabled=no (registry key missing)".into();
    }
    let key = RegKey(hkey);
    let mut bytes = 0u32;
    // SAFETY: key.0 is open with KEY_QUERY_VALUE; name is NUL-terminated UTF-16; querying size only.
    let rc = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut bytes,
        )
    };
    if rc == ERROR_SUCCESS {
        format!("enabled=yes (HKCU\\{RUN_SUBKEY}\\{VALUE_NAME})")
    } else {
        "enabled=no".into()
    }
}
