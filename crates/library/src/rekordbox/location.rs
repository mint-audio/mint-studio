//! rekordbox `Location` URLs and import path handling (docs/library.md, Location).

use super::PathMap;
use unicode_normalization::UnicodeNormalization;

/// The file-system conventions a path is read with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Platform {
    Windows,
    MacOs,
    Linux,
}

impl Platform {
    pub fn current() -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Linux
        }
    }

    /// Windows and macOS file systems compare names without case.
    pub fn case_insensitive(self) -> bool {
        self != Platform::Linux
    }
}

fn encode_into(out: &mut String, s: &str) {
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
}

fn drive_prefix(path: &str) -> Option<(&str, &str)> {
    let b = path.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')).then(|| path.split_at(2))
}

/// The `Location` of an absolute path: `file://localhost/` + the path with `/` separators,
/// percent-encoded as UTF-8 except unreserved characters, `/` and a drive letter's `:`; a UNC
/// path `\\host\share\…` becomes `file://host/share/…`.
pub(crate) fn encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 24);
    if let Some(unc) = path.strip_prefix("\\\\").or_else(|| path.strip_prefix("//")) {
        let unc = unc.replace('\\', "/");
        let (host, rest) = unc.split_once('/').unwrap_or((&unc, ""));
        out.push_str("file://");
        encode_into(&mut out, host);
        out.push('/');
        encode_into(&mut out, rest);
        return out;
    }
    out.push_str("file://localhost/");
    match drive_prefix(path) {
        Some((drive, rest)) => {
            out.push_str(drive);
            encode_into(&mut out, &rest.replace('\\', "/"));
        }
        None => encode_into(&mut out, path.strip_prefix('/').unwrap_or(path)),
    }
    out
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The absolute path of a `Location`, or `None` when it cannot be read (`location_unparsable`).
/// `/C:/…` becomes `C:\…` on Windows and `C:/…` elsewhere; `file://host/…` is a UNC path, read
/// on Windows only.
pub(crate) fn decode(url: &str, platform: Platform) -> Option<String> {
    let scheme = url.get(..7)?;
    if !scheme.eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &url[7..];
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    let path = percent_decode(path)?;
    if path.contains('\0') {
        return None;
    }
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        if platform != Platform::Windows {
            return None;
        }
        let host = percent_decode(host)?;
        return Some(format!("\\\\{host}{}", path.replace('/', "\\")));
    }
    let local = path.strip_prefix('/').filter(|p| drive_prefix(p).is_some()).map(str::to_owned).unwrap_or(path);
    Some(if platform == Platform::Windows { local.replace('/', "\\") } else { local })
}

fn normalise_separators(s: &str) -> String {
    s.replace('\\', "/")
}

/// Applies the first `path_map` entry whose `from` is a whole-component prefix of `path`;
/// separators are compared as `/` and the result uses the platform's.
pub(crate) fn map_path(path: &str, map: &[PathMap], platform: Platform) -> String {
    let norm = normalise_separators(path);
    for m in map {
        let from = normalise_separators(&m.from);
        let from = from.trim_end_matches('/');
        if from.is_empty() {
            continue;
        }
        let head = norm.get(..from.len());
        let matches = head.is_some_and(|h| if platform.case_insensitive() { h.eq_ignore_ascii_case(from) } else { h == from });
        let boundary = norm.len() == from.len() || norm.as_bytes().get(from.len()) == Some(&b'/');
        if matches && boundary {
            let to = normalise_separators(&m.to);
            let mapped = format!("{}{}", to.trim_end_matches('/'), &norm[from.len()..]);
            return if platform == Platform::Windows { mapped.replace('/', "\\") } else { mapped };
        }
    }
    path.to_owned()
}

/// The spellings of a path to try on disk and against stored locations: as given, and on macOS
/// also its NFC and NFD forms.
pub(crate) fn variants(path: &str, platform: Platform) -> Vec<String> {
    let mut out = vec![path.to_owned()];
    if platform == Platform::MacOs {
        for v in [path.nfc().collect::<String>(), path.nfd().collect::<String>()] {
            if !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

/// The key two paths of one import compare by.
pub(crate) fn path_key(path: &str, platform: Platform) -> String {
    let p: String = if platform == Platform::MacOs { path.nfc().collect() } else { path.to_owned() };
    if platform.case_insensitive() {
        p.to_lowercase()
    } else {
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_the_contract_examples() {
        assert_eq!(encode("C:\\Music\\A & B.mp3"), "file://localhost/C:/Music/A%20%26%20B.mp3");
        assert_eq!(encode("\\\\nas\\music\\a.mp3"), "file://nas/music/a.mp3");
        assert_eq!(encode("/Users/dj/Café.mp3"), "file://localhost/Users/dj/Caf%C3%A9.mp3");
        assert_eq!(encode("/a/b+c~d_e-f.g"), "file://localhost/a/b%2Bc~d_e-f.g");
    }

    #[test]
    fn decodes_every_accepted_form() {
        let linux = Platform::Linux;
        let win = Platform::Windows;
        assert_eq!(decode("file://localhost/Users/dj/Caf%C3%A9.mp3", linux).unwrap(), "/Users/dj/Café.mp3");
        assert_eq!(decode("file:///home/dj/a.mp3", linux).unwrap(), "/home/dj/a.mp3");
        assert_eq!(decode("file://localhost/C:/Music/A%20%26%20B.mp3", win).unwrap(), "C:\\Music\\A & B.mp3");
        assert_eq!(decode("file://localhost/C:/Music/x.mp3", linux).unwrap(), "C:/Music/x.mp3");
        assert_eq!(decode("file://nas/music/a.mp3", win).unwrap(), "\\\\nas\\music\\a.mp3");
        assert_eq!(decode("file://nas/music/a.mp3", linux), None);
        // `+` is a literal plus and raw non-ASCII is accepted.
        assert_eq!(decode("file://localhost/a+b/Café.mp3", linux).unwrap(), "/a+b/Café.mp3");
        // Invalid UTF-8 and broken escapes are refused.
        assert_eq!(decode("file://localhost/a%FF.mp3", linux), None);
        assert_eq!(decode("file://localhost/a%2.mp3", linux), None);
        assert_eq!(decode("http://localhost/a.mp3", linux), None);
        for p in ["C:\\Music\\A & B.mp3", "\\\\nas\\music\\a.mp3"] {
            assert_eq!(decode(&encode(p), win).unwrap(), p);
        }
        assert_eq!(decode(&encode("/Users/dj/Café [1].mp3"), linux).unwrap(), "/Users/dj/Café [1].mp3");
    }

    #[test]
    fn path_map_takes_the_first_whole_component_match() {
        let map = vec![
            PathMap { from: "C:\\Music".into(), to: "/Volumes/Music".into() },
            PathMap { from: "C:".into(), to: "/Volumes/C".into() },
        ];
        assert_eq!(map_path("C:/Music/A.mp3", &map, Platform::MacOs), "/Volumes/Music/A.mp3");
        assert_eq!(map_path("c:\\music\\A.mp3", &map, Platform::MacOs), "/Volumes/Music/A.mp3");
        assert_eq!(map_path("C:/Musical/A.mp3", &map, Platform::MacOs), "/Volumes/C/Musical/A.mp3");
        assert_eq!(map_path("c:\\music\\A.mp3", &map, Platform::Linux), "c:\\music\\A.mp3");
        let back = vec![PathMap { from: "/Users/dj".into(), to: "D:\\DJ".into() }];
        assert_eq!(map_path("/Users/dj/a.mp3", &back, Platform::Windows), "D:\\DJ\\a.mp3");
    }

    #[test]
    fn macos_tries_both_normal_forms() {
        let nfd = "Cafe\u{301}.mp3";
        let v = variants(nfd, Platform::MacOs);
        assert!(v.contains(&"Café.mp3".to_owned()));
        assert_eq!(variants(nfd, Platform::Linux).len(), 1);
        assert_eq!(path_key(nfd, Platform::MacOs), path_key("CAFÉ.mp3", Platform::MacOs));
    }
}
