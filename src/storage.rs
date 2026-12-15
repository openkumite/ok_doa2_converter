//! The gallery works on extracted files. A pack instead reads individual ROM members
//! from the data track on demand and sends completed files straight to its VFS.
use anyhow::{Context, Result, anyhow, ensure};
use ok_converter_common::{disc::Iso, io::Vfs};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
};
pub(crate) enum Storage<'a> {
    Gallery,
    Pack { iso: Mutex<Iso>, members: BTreeMap<PathBuf, (u32, u32)>, output: &'a dyn Vfs },
}

fn key(p: &Path) -> Result<String> {
    ensure!(
        !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, std::path::Component::Normal(_))),
        "invalid pack path {}",
        p.display()
    );
    Ok(p.to_string_lossy().replace('\\', "/"))
}

impl Storage<'_> {
    pub fn read(&self, p: impl AsRef<Path>) -> Result<Vec<u8>> {
        let p = p.as_ref();
        match self {
            Self::Gallery => Ok(std::fs::read(p)?),
            Self::Pack { iso, members, .. } => {
                let &(lba, len) = members.get(p).with_context(|| format!("missing {}", p.display()))?;
                iso.lock().map_err(|_| anyhow!("disc reader poisoned"))?.read_file(lba, len)
            }
        }
    }
    pub fn exists(&self, p: &Path) -> bool {
        match self {
            Self::Gallery => p.exists(),
            Self::Pack { members, output, .. } => members.contains_key(p) || key(p).is_ok_and(|k| output.exists(&k)),
        }
    }
    pub fn write(&self, p: impl AsRef<Path>, data: impl AsRef<[u8]>) -> Result<()> {
        let p = p.as_ref();
        match self {
            Self::Gallery => {
                if let Some(dir) = p.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                Ok(std::fs::write(p, data)?)
            }
            Self::Pack { output, .. } => output.write(&key(p)?, data.as_ref()),
        }
    }
    pub fn children(&self, dir: &Path, dirs: bool) -> Result<Vec<PathBuf>> {
        match self {
            Self::Gallery => Ok(std::fs::read_dir(dir)?
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir() == dirs)
                .collect()),
            Self::Pack { members, .. } => {
                let mut result = BTreeSet::new();
                for p in members.keys().filter_map(|p| p.strip_prefix(dir).ok()) {
                    let mut parts = p.iter();
                    if let Some(first) = parts.next()
                        && parts.next().is_some() == dirs
                    {
                        result.insert(dir.join(first));
                    }
                }
                Ok(result.into_iter().collect())
            }
        }
    }
}
