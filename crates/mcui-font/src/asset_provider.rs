use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// Lightweight asset reader abstraction so `mcui-font` operates independently
/// of `mcui-json` or any higher-level virtual filesystem.
pub trait FontAssetProvider {
    /// Read raw bytes for a pack-relative path such as `"font/default8.png"`
    /// or `"font/smooth/remapping.dat"`. Returns `None` if not found in any pack.
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>>;
}

impl<T: FontAssetProvider + ?Sized> FontAssetProvider for &T {
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>> {
        (**self).read_bytes(rel_path)
    }
}

impl<T: FontAssetProvider + ?Sized> FontAssetProvider for Box<T> {
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>> {
        (**self).read_bytes(rel_path)
    }
}

impl<T: FontAssetProvider + ?Sized> FontAssetProvider for Rc<T> {
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>> {
        (**self).read_bytes(rel_path)
    }
}

impl<T: FontAssetProvider + ?Sized> FontAssetProvider for Arc<T> {
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>> {
        (**self).read_bytes(rel_path)
    }
}

/// Priority-ordered stack of filesystem pack root directories.
///
/// Index `0` has highest priority (wins lookups first), matching Bedrock's
/// resource-pack stack: `[user_packs..., vanilla_netease, vanilla, vanilla_base, ...]`.
#[derive(Debug, Clone, Default)]
pub struct DirStackFontProvider {
    pub roots: Vec<PathBuf>,
}

impl DirStackFontProvider {
    /// Create a provider from an ordered list of pack root directories (index 0 = highest priority).
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self { roots }
    }

    /// Build the standard NetEase 3.11 Windows pack stack from a `data/` directory
    /// (e.g. `D:\MCStudioDownload\game\MinecraftPE_Netease\3.11.0.499929\data`),
    /// optionally prepending higher-priority user/mod resource packs.
    pub fn from_netease_data_dir<P: AsRef<Path>>(data_dir: P, extra_packs: &[PathBuf]) -> Self {
        let data = data_dir.as_ref();
        let mut roots = Vec::with_capacity(extra_packs.len() + 4);
        roots.extend(extra_packs.iter().cloned());
        roots.push(data.join("resource_packs").join("vanilla_netease"));
        roots.push(data.join("resource_packs").join("vanilla"));
        roots.push(data.join("resource_packs").join("vanilla_base"));
        roots.push(data.to_path_buf());
        Self { roots }
    }

    /// Push a lower-priority fallback root directory onto the end of the stack.
    pub fn push_root<P: Into<PathBuf>>(&mut self, root: P) {
        self.roots.push(root.into());
    }

    /// Resolve a pack-relative path to the first existing file on disk.
    pub fn resolve_path(&self, rel_path: &str) -> Option<PathBuf> {
        let clean = normalize_rel_path(rel_path)?;
        for root in &self.roots {
            let candidate = root.join(&clean);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
}

impl FontAssetProvider for DirStackFontProvider {
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>> {
        let path = self.resolve_path(rel_path)?;
        fs::read(path).ok()
    }
}

/// In-memory asset provider primarily intended for deterministic unit tests.
#[derive(Debug, Clone, Default)]
pub struct MemoryFontProvider {
    files: HashMap<String, Vec<u8>>,
}

impl MemoryFontProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert<S: Into<String>>(&mut self, rel_path: S, bytes: Vec<u8>) {
        let key = normalize_key(&rel_path.into());
        self.files.insert(key, bytes);
    }
}

impl FontAssetProvider for MemoryFontProvider {
    fn read_bytes(&self, rel_path: &str) -> Option<Vec<u8>> {
        let key = normalize_key(rel_path);
        self.files.get(&key).cloned()
    }
}

fn normalize_key(rel_path: &str) -> String {
    rel_path
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string()
}

fn normalize_rel_path(rel_path: &str) -> Option<PathBuf> {
    let normalized = rel_path.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => out.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}
