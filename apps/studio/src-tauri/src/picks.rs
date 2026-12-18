//! Paths the user chose in a system dialog this session. A path the webview names for the file system is honoured only
//! when it is one of these (or lies in a chosen folder), in the library, in the clip store or in a source's granted folder.
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

/// What a dialog chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pick {
    /// An existing file to read.
    File,
    /// A folder to read from or write into.
    Folder,
    /// A file to write.
    Save,
}

#[derive(Default)]
pub struct Picks {
    chosen: Mutex<HashSet<(Pick, PathBuf)>>,
}

/// The real absolute form of `path`, for a file that may not exist yet too: its parent resolved, then its name. `None` for
/// a relative path, a name of `..` or `.`, or a parent that does not exist.
pub fn canonical(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    if let Ok(real) = path.canonicalize() {
        return Some(real);
    }
    let name = match path.components().next_back()? {
        Component::Normal(name) => name,
        _ => return None,
    };
    Some(path.parent()?.canonicalize().ok()?.join(name))
}

/// Whether `path` is `root` or lies below it, both resolved.
pub fn within(path: &Path, root: &Path) -> bool {
    match (canonical(path), canonical(root)) {
        (Some(path), Some(root)) => path.starts_with(root),
        _ => false,
    }
}

impl Picks {
    /// Remembers a path a dialog returned and answers its resolved form.
    pub fn remember(&self, kind: Pick, path: &Path) -> Option<PathBuf> {
        let real = canonical(path)?;
        self.chosen.lock().expect("picks lock").insert((kind, real.clone()));
        Some(real)
    }

    fn any(&self, test: impl Fn(Pick, &Path) -> bool) -> bool {
        self.chosen.lock().expect("picks lock").iter().any(|(kind, chosen)| test(*kind, chosen))
    }

    /// A file the user chose to open, or one inside a folder the user chose.
    pub fn readable(&self, path: &Path) -> bool {
        let Some(real) = canonical(path) else { return false };
        self.any(|kind, chosen| match kind {
            Pick::File => real == chosen,
            Pick::Folder => real.starts_with(chosen),
            Pick::Save => false,
        })
    }

    /// A folder the user chose.
    pub fn folder(&self, path: &Path) -> bool {
        let Some(real) = canonical(path) else { return false };
        self.any(|kind, chosen| kind == Pick::Folder && real == chosen)
    }

    /// A file the user chose to save to, or a new file inside a folder the user chose.
    pub fn writable(&self, path: &Path) -> bool {
        let Some(real) = canonical(path) else { return false };
        self.any(|kind, chosen| match kind {
            Pick::Save => real == chosen,
            Pick::Folder => real.starts_with(chosen) && real != chosen,
            Pick::File => false,
        })
    }

    /// Anything chosen this session, or inside a chosen folder.
    pub fn known(&self, path: &Path) -> bool {
        let Some(real) = canonical(path) else { return false };
        self.any(|kind, chosen| if kind == Pick::Folder { real.starts_with(chosen) } else { real == chosen })
    }

    /// What the UI's commands may name, as the control executor's grants: files and folders chosen to read, and files
    /// chosen to save with the folders (to write into).
    pub fn granted(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let chosen = self.chosen.lock().expect("picks lock");
        let read = chosen.iter().filter(|(kind, _)| *kind != Pick::Save).map(|(_, p)| p.clone()).collect();
        let write = chosen.iter().filter(|(kind, _)| *kind != Pick::File).map(|(_, p)| p.clone()).collect();
        (read, write)
    }

    /// The folders chosen this session.
    pub fn folders(&self) -> Vec<PathBuf> {
        self.chosen.lock().expect("picks lock").iter().filter(|(kind, _)| *kind == Pick::Folder).map(|(_, p)| p.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_user_chose_passes() {
        let root = crate::testutil::scratch_dir("picks");
        let music = root.join("music");
        std::fs::create_dir_all(music.join("sub")).unwrap();
        std::fs::write(music.join("sub/a.wav"), b"x").unwrap();
        std::fs::write(root.join("other.xml"), b"x").unwrap();
        let picks = Picks::default();
        assert!(!picks.readable(&music.join("sub/a.wav")));
        picks.remember(Pick::Folder, &music).unwrap();
        assert!(picks.readable(&music.join("sub/a.wav")));
        assert!(picks.readable(&music.join("sub/../sub/a.wav")));
        assert!(!picks.readable(&music.join("../other.xml")), "a .. may not climb out of the chosen folder");
        assert!(!picks.readable(Path::new("relative/a.wav")));
        assert!(picks.folder(&music) && !picks.folder(&music.join("sub")));
        assert!(picks.writable(&music.join("new.xml")) && !picks.writable(&music));

        picks.remember(Pick::Save, &root.join("export.xml")).unwrap();
        assert!(picks.writable(&root.join("export.xml")));
        assert!(!picks.writable(&root.join("other.xml")));
        assert!(!picks.readable(&root.join("export.xml")), "a save target is not a file to read");
        assert!(canonical(&root.join("missing/x.xml")).is_none());
        assert!(canonical(&root.join("..")).is_some() && canonical(&root.join("nope/..")).is_none());
    }
}
