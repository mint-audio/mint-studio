//! Facts about the volume an export goes to: free space, FAT32, and whether a folder is writable.

use std::io;
use std::path::Path;

/// Free space for this user and whether the file system is FAT32 (4 GiB file limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Volume {
    pub free_bytes: u64,
    pub fat32: bool,
}

#[cfg(unix)]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
}

#[cfg(unix)]
pub(crate) fn probe(path: &Path) -> io::Result<Volume> {
    let c = c_path(path)?;
    // SAFETY: `c` is a valid NUL-terminated path and `vfs` is a plain C struct the call fills.
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut vfs) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let free_bytes = (vfs.f_bavail as u64).saturating_mul(vfs.f_frsize as u64);
    Ok(Volume { free_bytes, fat32: is_fat(&c)? })
}

#[cfg(target_os = "linux")]
fn is_fat(c: &std::ffi::CStr) -> io::Result<bool> {
    const MSDOS_SUPER_MAGIC: i64 = 0x4d44;
    // SAFETY: as in `probe`.
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut fs) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fs.f_type as i64 == MSDOS_SUPER_MAGIC)
}

#[cfg(target_os = "macos")]
fn is_fat(c: &std::ffi::CStr) -> io::Result<bool> {
    // SAFETY: as in `probe`; `f_fstypename` is NUL-terminated by the kernel.
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut fs) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let name = unsafe { std::ffi::CStr::from_ptr(fs.f_fstypename.as_ptr()) };
    Ok(name.to_bytes() == b"msdos")
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn is_fat(_: &std::ffi::CStr) -> io::Result<bool> {
    Ok(false)
}

#[cfg(unix)]
pub(crate) fn writable_dir(path: &Path) -> bool {
    path.is_dir() && c_path(path).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
}

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub(crate) fn probe(path: &Path) -> io::Result<Volume> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeInformationW, GetVolumePathNameW};
    let p = wide(path);
    let mut free = 0u64;
    // SAFETY: `p` is NUL-terminated and outlives the calls; the out pointers are valid.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(p.as_ptr()), Some(&mut free), None, None) }.map_err(|e| io::Error::other(e.to_string()))?;
    let mut root = vec![0u16; 1024];
    unsafe { GetVolumePathNameW(PCWSTR(p.as_ptr()), &mut root) }.map_err(|e| io::Error::other(e.to_string()))?;
    let mut fs_name = vec![0u16; 64];
    unsafe { GetVolumeInformationW(PCWSTR(root.as_ptr()), None, None, None, None, Some(&mut fs_name)) }.map_err(|e| io::Error::other(e.to_string()))?;
    let end = fs_name.iter().position(|c| *c == 0).unwrap_or(fs_name.len());
    let name = String::from_utf16_lossy(&fs_name[..end]);
    Ok(Volume { free_bytes: free, fat32: name.eq_ignore_ascii_case("FAT32") || name.eq_ignore_ascii_case("FAT") })
}

#[cfg(windows)]
pub(crate) fn writable_dir(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_dir() && !m.permissions().readonly())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temporary_folder_is_writable_with_free_space() {
        let dir = tempfile::tempdir().unwrap();
        assert!(writable_dir(dir.path()));
        assert!(!writable_dir(&dir.path().join("missing")));
        let v = probe(dir.path()).unwrap();
        assert!(v.free_bytes > 0);
        assert!(probe(&dir.path().join("missing")).is_err());
    }
}
