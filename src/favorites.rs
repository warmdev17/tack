use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::config::Config;

#[derive(Debug, Clone)]
pub struct FavoritesStore {
    path: PathBuf,
    ids: BTreeSet<String>,
}

impl FavoritesStore {
    pub fn default_path() -> PathBuf {
        Config::state_dir().join("favorites.json")
    }

    pub fn load() -> Self {
        Self::load_from_path(Self::default_path())
    }

    pub fn load_from_path(path: PathBuf) -> Self {
        let ids = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .map(|list| list.into_iter().collect())
            .unwrap_or_default();
        Self { path, ids }
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn ids(&self) -> &BTreeSet<String> {
        &self.ids
    }

    /// Toggle `id` in favorites, persist atomically, and return the new favorite state.
    pub fn toggle(&mut self, id: &str) -> Result<bool> {
        let now_fav = if self.ids.remove(id) {
            false
        } else {
            self.ids.insert(id.to_string());
            true
        };
        self.save()?;
        Ok(now_fav)
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        if self.ids.remove(id) {
            self.save()?;
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed creating state dir {}", parent.display()))?;
        }
        let ordered: Vec<&str> = self.ids.iter().map(String::as_str).collect();
        let json =
            serde_json::to_string_pretty(&ordered).context("failed serializing favorites JSON")?;
        let tmp = self
            .path
            .with_file_name(format!(".favorites.{}.tmp", std::process::id()));
        fs::write(&tmp, json)
            .with_context(|| format!("failed writing temp favorites at {}", tmp.display()))?;
        fs::rename(&tmp, &self.path).with_context(|| {
            let _ = fs::remove_file(&tmp);
            format!("failed saving favorites to {}", self.path.display())
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn favorites_toggle_and_reload_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("tack/favorites.json");
        let mut store = FavoritesStore::load_from_path(path.clone());
        assert!(store.is_empty());

        assert!(store.toggle("file:a.png").unwrap());
        assert!(store.toggle("clip:42").unwrap());
        assert_eq!(store.len(), 2);
        assert!(store.contains("file:a.png"));

        let reloaded = FavoritesStore::load_from_path(path.clone());
        assert_eq!(reloaded.len(), 2);
        assert!(reloaded.contains("clip:42"));

        assert!(!store.toggle("file:a.png").unwrap());
        let reloaded2 = FavoritesStore::load_from_path(path);
        assert_eq!(reloaded2.len(), 1);
        assert!(!reloaded2.contains("file:a.png"));
    }
}
