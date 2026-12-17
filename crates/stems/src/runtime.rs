//! ONNX Runtime provisioning: one runtime pack directory per provider, loaded dynamically.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use ort::environment::Environment;

use crate::error::SplitError;
use crate::types::{ErrorCode, Provider};

#[cfg(windows)]
pub(crate) const LIBRARY: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
pub(crate) const LIBRARY: &str = "libonnxruntime.dylib";
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) const LIBRARY: &str = "libonnxruntime.so";

/// `<dir>/cuda`, `<dir>/directml`, `<dir>/coreml`, `<dir>/cpu`, each holding the runtime library and the provider libraries it needs.
/// CPU uses the runtime this process already loaded, else its own pack or any other present one (each includes the CPU provider).
#[derive(Debug, Clone)]
pub struct Packs {
    dir: PathBuf,
}

impl Packs {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf() }
    }

    pub fn library(&self, provider: Provider) -> Option<PathBuf> {
        if provider == Provider::Cpu {
            if let Some(loaded) = loaded() {
                return Some(loaded);
            }
        }
        let order: &[Provider] = match provider {
            Provider::Cpu => &[Provider::Cpu, Provider::Cuda, Provider::Directml, Provider::Coreml],
            Provider::Cuda => &[Provider::Cuda],
            Provider::Directml => &[Provider::Directml],
            Provider::Coreml => &[Provider::Coreml],
        };
        order.iter().map(|p| self.dir.join(p.as_str()).join(LIBRARY)).find(|p| p.is_file())
    }
}

struct Loaded {
    library: PathBuf,
    environment: Environment,
}

static LOADED: OnceLock<Mutex<Option<Loaded>>> = OnceLock::new();

/// The runtime library this process loaded, if any.
pub fn loaded() -> Option<PathBuf> {
    LOADED.get()?.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|l| l.library.clone())
}

/// Loads the runtime at `library` for this process (once; a different library afterwards is refused) and returns the environment.
pub fn load(library: &Path) -> Result<Environment, SplitError> {
    let fail = |m: String| SplitError::new(ErrorCode::ProviderLoadFailed, m);
    let mut slot = LOADED.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(loaded) = slot.as_ref() {
        return if loaded.library == library {
            Ok(loaded.environment.clone())
        } else {
            Err(fail(format!("this process already loaded {}; {} needs a separate process", loaded.library.display(), library.display())))
        };
    }
    let dir = library.parent().ok_or_else(|| fail("runtime library has no directory".into()))?;
    prepare_environment(dir);
    let builder = ort::init_from(library).map_err(|e| fail(format!("{}: {e}", library.display())))?;
    let environment = builder.build().map_err(|e| fail(format!("{}: {e}", library.display())))?;
    *slot = Some(Loaded { library: library.to_path_buf(), environment: environment.clone() });
    Ok(environment)
}

/// Provider libraries (CUDA, cuDNN) are found next to the runtime; device numbers must match `nvidia-smi`.
fn prepare_environment(dir: &Path) {
    #[cfg(windows)]
    {
        // A relative entry would break once a provider DLL loads its dependencies from another working directory.
        let mut path = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf()).into_os_string();
        path.push(";");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        std::env::set_var("PATH", path);
    }
    #[cfg(not(windows))]
    let _ = dir;
    std::env::set_var("CUDA_DEVICE_ORDER", "PCI_BUS_ID");
}

#[repr(C)]
struct ApiBase {
    get_api: unsafe extern "C" fn(u32) -> *const std::ffi::c_void,
    get_version_string: unsafe extern "C" fn() -> *const std::ffi::c_char,
}

/// Version of an ONNX Runtime library, e.g. `1.32.0`, from its `OrtGetApiBase().GetVersionString`.
pub fn library_version(library: &Path) -> Result<String, SplitError> {
    let fail = |m: String| SplitError::new(ErrorCode::ProviderLoadFailed, format!("{}: {m}", library.display()));
    // Loading runs the library's initialisers; callers do this in a worker process.
    let lib = unsafe { libloading::Library::new(library) }.map_err(|e| fail(e.to_string()))?;
    let get_base: libloading::Symbol<unsafe extern "C" fn() -> *const ApiBase> = unsafe { lib.get(b"OrtGetApiBase") }.map_err(|e| fail(e.to_string()))?;
    let base = unsafe { get_base() };
    if base.is_null() {
        return Err(fail("OrtGetApiBase returned null".into()));
    }
    let text = unsafe { std::ffi::CStr::from_ptr(((*base).get_version_string)()) };
    Ok(text.to_string_lossy().into_owned())
}
