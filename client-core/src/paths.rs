use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::{Context, Result, anyhow};

static APP_PATHS: OnceLock<AppPaths> = OnceLock::new();

#[derive(Clone, Debug)]
pub struct AppPaths {
    root: PathBuf,
    database: PathBuf,
    logs: PathBuf,
    image_cache: PathBuf,
    streaming_server: PathBuf,
    streaming_server_cache: PathBuf,
    mpv: PathBuf,
    plugins: PathBuf,
    updates: PathBuf,
    downloads: PathBuf,
}

impl AppPaths {
    fn from_root(root: PathBuf) -> Self {
        let cache = root.join("cache");
        Self {
            database: root.join("stremio.db"),
            logs: root.join("logs"),
            image_cache: cache.join("image-cache-v1"),
            streaming_server: root.join("streaming-server"),
            streaming_server_cache: cache.join("streaming-server"),
            mpv: root.join("mpv"),
            plugins: root.join("plugins"),
            updates: root.join("updates"),
            downloads: root.join("downloads"),
            root,
        }
    }

    fn resolve() -> Result<Self> {
        if let Some(override_root) =
            std::env::var_os("STREMIO_DATA_DIR").filter(|value| !value.is_empty())
        {
            return Ok(Self::from_root(PathBuf::from(override_root)));
        }
        let platform_root = dirs::data_local_dir().ok_or_else(|| {
            anyhow!("the operating system did not provide a local application-data directory")
        })?;
        Ok(Self::from_root(platform_root.join("stremio-native")))
    }

    fn create_directories(&self) -> Result<()> {
        for directory in [
            &self.root,
            &self.logs,
            &self.image_cache,
            &self.streaming_server,
            &self.streaming_server.join("logs"),
            &self.streaming_server.join("localFiles"),
            &self.streaming_server_cache,
            &self.mpv,
            &self.plugins,
            &self.updates,
            &self.downloads,
        ] {
            std::fs::create_dir_all(directory)
                .with_context(|| format!("failed to create {}", directory.display()))?;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> &Path {
        &self.database
    }

    pub fn logs(&self) -> &Path {
        &self.logs
    }

    pub fn image_cache(&self) -> &Path {
        &self.image_cache
    }

    pub fn streaming_server(&self) -> &Path {
        &self.streaming_server
    }

    pub fn streaming_server_cache(&self) -> &Path {
        &self.streaming_server_cache
    }

    pub fn mpv(&self) -> &Path {
        &self.mpv
    }

    #[cfg(any(feature = "plugins", test))]
    pub fn plugins(&self) -> &Path {
        &self.plugins
    }

    #[cfg(any(target_os = "windows", test))]
    pub fn updates(&self) -> &Path {
        &self.updates
    }

    pub fn downloads(&self) -> &Path {
        &self.downloads
    }
}

pub fn initialize() -> Result<&'static AppPaths> {
    if let Some(paths) = APP_PATHS.get() {
        return Ok(paths);
    }

    let paths = AppPaths::resolve()?;
    paths.create_directories()?;
    let _ = APP_PATHS.set(paths);
    APP_PATHS
        .get()
        .ok_or_else(|| anyhow!("application path registry could not be initialized"))
}

#[cfg(test)]
pub fn initialize_for_test(root: PathBuf) {
    let _ = APP_PATHS.set(AppPaths::from_root(root));
}

pub fn get() -> &'static AppPaths {
    APP_PATHS
        .get()
        .expect("application paths must be initialized before subsystem startup")
}

#[cfg(test)]
mod tests {
    use super::AppPaths;
    use std::path::PathBuf;

    #[test]
    fn resolver_uses_stremio_native_suffix() {
        let paths = AppPaths::resolve().expect("platform data directory should resolve");

        assert_eq!(
            paths.root().file_name().and_then(|name| name.to_str()),
            Some("stremio-native")
        );
    }

    #[test]
    fn every_derived_path_stays_below_root() {
        let paths = AppPaths::from_root(PathBuf::from("platform-data").join("stremio-native"));
        let derived = [
            paths.database(),
            paths.logs(),
            paths.image_cache(),
            paths.streaming_server(),
            paths.streaming_server_cache(),
            paths.mpv(),
            paths.plugins(),
            paths.updates(),
            paths.downloads(),
        ];

        assert!(
            derived
                .into_iter()
                .all(|path| path.starts_with(paths.root()))
        );
    }
}
