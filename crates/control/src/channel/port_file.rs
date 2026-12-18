//! `<data dir>/control/port.json` (`control-port-file`): written atomically, readable by the user only.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ChannelVersion;
use crate::schemas::{contracts, first_error};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortFile {
    pub schema_version: u32,
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub app_version: String,
    pub channel: ChannelVersion,
    pub started_at: String,
}

pub fn port_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join("control").join("port.json")
}

/// 32 random bytes, base64url without padding (43 characters).
pub fn new_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(format!("no system randomness: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Reads and checks the port file; `None` when there is none.
pub fn read_port_file(path: &Path) -> io::Result<Option<PortFile>> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let value: Value = serde_json::from_slice(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if let Some((pointer, message)) = first_error(&contracts().port_file, &value) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("port file at {pointer}: {message}")));
    }
    serde_json::from_value(value).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Whether process `pid` still runs; a port file whose app is gone names a port anyone may have bound since.
#[cfg(target_os = "linux")]
pub(crate) fn pid_alive(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// Whether process `pid` still runs (`kill -0`, which signals nothing).
#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether process `pid` still runs: it opens and has no exit code yet.
#[cfg(windows)]
pub(crate) fn pid_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    /// The exit code `GetExitCodeProcess` reports for a process that has not exited.
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: the handle OpenProcess returns is closed before returning, and `code` outlives the call writing it.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let queried = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        queried.is_ok() && code == STILL_ACTIVE
    }
}

/// Writes the port file through a user-only temp file renamed into place.
pub fn write_port_file(path: &Path, port_file: &PortFile) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "port file path has no folder"))?;
    fs::create_dir_all(dir)?;
    let temp = dir.join(format!("port.json.{}.tmp", std::process::id()));
    match fs::remove_file(&temp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file = create_private(&temp)?;
    let written = serde_json::to_vec_pretty(port_file)
        .map_err(io::Error::other)
        .and_then(|bytes| file.write_all(&bytes))
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|_| fs::rename(&temp, path)) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    Ok(())
}

#[cfg(unix)]
fn create_private(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Creates the file empty, then replaces its DACL with one entry granting the current user full access and
/// nothing inherited, before any byte of the token is written.
#[cfg(windows)]
fn create_private(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(e) = windows_acl::restrict_to_current_user(path) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(file)
}

#[cfg(windows)]
mod windows_acl {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_SUCCESS, GENERIC_ALL, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W, SET_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
    };
    use windows::Win32::Security::{
        GetTokenInformation, TokenUser, ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE, PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    pub(super) fn restrict_to_current_user(path: &Path) -> io::Result<()> {
        // SAFETY: every pointer passed below points into buffers that live until the call returns; the token
        // handle and the ACL allocated by SetEntriesInAclW are released on every path.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(io::Error::other)?;
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
            let got = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr() as *mut c_void), len, &mut len);
            let _ = CloseHandle(token);
            got.map_err(io::Error::other)?;
            let user = &*(buffer.as_ptr() as *const TOKEN_USER);
            let entry = EXPLICIT_ACCESS_W {
                grfAccessPermissions: GENERIC_ALL.0,
                grfAccessMode: SET_ACCESS,
                grfInheritance: NO_INHERITANCE,
                Trustee: TRUSTEE_W {
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_USER,
                    ptstrName: PWSTR(user.User.Sid.0 as *mut u16),
                    ..Default::default()
                },
            };
            let mut acl: *mut ACL = std::ptr::null_mut();
            let set = SetEntriesInAclW(Some(&[entry]), None, &mut acl);
            if set != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(set.0 as i32));
            }
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let applied = SetNamedSecurityInfoW(
                PCWSTR(wide.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(acl),
                None,
            );
            let _ = LocalFree(Some(HLOCAL(acl as *mut c_void)));
            if applied != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(applied.0 as i32));
            }
            Ok(())
        }
    }
}
