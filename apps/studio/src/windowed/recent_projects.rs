use bevy::prelude::Resource;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const LIMIT: usize = 5;

#[derive(Resource)]
pub(super) struct RecentProjects {
    file: Option<PathBuf>,
    roots: Vec<PathBuf>,
}

impl RecentProjects {
    pub(super) fn load() -> Self {
        Self::read(dirs::config_dir().map(|dir| dir.join("arcana").join("recent-projects.json")))
    }

    pub(super) fn read(file: Option<PathBuf>) -> Self {
        let mut roots: Vec<PathBuf> = file
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        roots.truncate(LIMIT);
        Self { file, roots }
    }

    pub(super) fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub(super) fn remember(&mut self, root: &Path) {
        let result = self.record(root);
        if let Err(error) = result {
            eprintln!("studio: could not save recent projects: {error}");
        }
    }

    fn record(&mut self, root: &Path) -> io::Result<()> {
        let root = root.canonicalize()?;
        self.roots.retain(|path| *path != root);
        self.roots.insert(0, root);
        self.roots.truncate(LIMIT);

        if let Some(file) = &self.file {
            let folder = file.parent().expect("recent projects file has a parent");
            fs::create_dir_all(folder)?;
            let mut temp = tempfile::NamedTempFile::new_in(folder)?;
            temp.write_all(&serde_json::to_vec_pretty(&self.roots)?)?;
            temp.persist(file)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_persisted_and_orders_reopened_projects_first() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config/recent-projects.json");
        let mut history = RecentProjects::read(Some(file.clone()));
        let projects: Vec<_> = (0..=LIMIT)
            .map(|i| {
                let path = folder.path().join(format!("project-{i}"));
                fs::create_dir(&path).unwrap();
                history.record(&path).unwrap();
                path.canonicalize().unwrap()
            })
            .collect();
        assert_eq!(history.roots.len(), LIMIT);
        assert!(!history.roots.contains(&projects[0]));
        history.record(&projects[1].join(".")).unwrap();
        assert_eq!(history.roots[0], projects[1]);
        assert_eq!(history.roots[1], projects[LIMIT]);
        assert_eq!(history.roots.len(), LIMIT);
        assert_eq!(RecentProjects::read(Some(file)).roots, history.roots);
    }

    #[test]
    fn invalid_history_starts_empty() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("recent-projects.json");
        fs::write(&file, b"{").unwrap();
        assert!(RecentProjects::read(Some(file)).roots().is_empty());
    }
}
