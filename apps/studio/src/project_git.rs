//! Per-project Git connection settings. Credentials stay in the environment or Git helpers.

use crate::studio_git::GitConfig;
use arcana_storage::Digest;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn load(project_root: &Path) -> Result<Option<GitConfig>, String> {
    load_at(project_root, &config_home()?)
}

pub fn save(project_root: &Path, config: &GitConfig) -> Result<(), String> {
    save_at(project_root, &config_home()?, config)
}

fn config_home() -> Result<PathBuf, String> {
    dirs::config_dir().ok_or_else(|| "No user configuration directory.".into())
}

fn settings_path(project_root: &Path, config_home: &Path) -> Result<PathBuf, String> {
    private_project_path(project_root, config_home, "project-git")
}

pub fn private_project_path(
    project_root: &Path,
    config_home: &Path,
    category: &str,
) -> Result<PathBuf, String> {
    let resolve = |error| format!("Could not resolve the project data directory: {error}");
    let project = project_root.canonicalize().map_err(resolve)?;
    let dir = config_home.join("arcana").join(category);
    let mut ancestor = dir.as_path();
    let mut missing = Vec::new();
    let mut resolved = loop {
        match ancestor.canonicalize() {
            Ok(path) => break path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(ancestor.file_name().ok_or_else(|| resolve(error))?);
                ancestor = ancestor.parent().expect("a filename has a parent");
            }
            Err(error) => return Err(resolve(error)),
        }
    };
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    if !project.is_dir() || resolved.starts_with(&project) {
        return Err("Private data require a user directory outside the project.".into());
    }
    let key = Digest::of(project.as_os_str().as_encoded_bytes());
    let path = resolved.join(format!("{key}.json"));
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.is_file() => Err("Private data must be a regular file.".into()),
        Ok(_) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(error) => Err(resolve(error)),
    }
}

fn load_at(project_root: &Path, config_home: &Path) -> Result<Option<GitConfig>, String> {
    let path = settings_path(project_root, config_home)?;
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not open Git settings: {error}")),
    };
    let config: GitConfig =
        serde_json::from_reader(file).map_err(|_| "Invalid project Git settings.".to_string())?;
    config
        .validate_for_save()
        .map_err(|error| error.to_string())?;
    Ok(Some(config))
}

fn save_at(project_root: &Path, config_home: &Path, config: &GitConfig) -> Result<(), String> {
    config
        .validate_for_save()
        .map_err(|error| error.to_string())?;
    let path = settings_path(project_root, config_home)?;
    let dir = path.parent().expect("settings filename has a parent");
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut file, config)?;
        file.write_all(b"\n")?;
        file.as_file().sync_all()?;
        file.persist(&path)?;
        Ok(())
    };
    write().map_err(|error| format!("Could not save Git settings: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_only_the_connection_and_environment_variable_name_per_project() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let config = GitConfig {
            repository: "arcana-demo".into(),
            remote_url: Some("https://github.com/team/arcana-demo.git".into()),
            token_env: Some("ARCANA_TEST_GIT_TOKEN".into()),
            ..GitConfig::default()
        };
        assert_eq!(load_at(first.path(), home.path()).unwrap(), None);
        save_at(first.path(), home.path(), &config).unwrap();
        assert_eq!(load_at(first.path(), home.path()).unwrap(), Some(config));
        assert_eq!(load_at(second.path(), home.path()).unwrap(), None);
        assert_eq!(first.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn refuses_credential_url_without_overwriting_settings() {
        let root = tempfile::tempdir().unwrap();
        let clean = GitConfig::default();
        let home = tempfile::tempdir().unwrap();
        save_at(root.path(), home.path(), &clean).unwrap();
        let unsafe_config = GitConfig {
            remote_url: Some("https://secret@example.com/team/repo.git".into()),
            ..clean.clone()
        };
        let error = save_at(root.path(), home.path(), &unsafe_config).unwrap_err();
        assert!(!error.contains("secret@"));
        assert_eq!(load_at(root.path(), home.path()).unwrap(), Some(clean));
    }
}
