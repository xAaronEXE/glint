use serde::Serialize;
use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub buffer_dir: PathBuf,
    pub thumbs_dir: PathBuf,
    pub managed_bin_dir: PathBuf,
    pub config_file: PathBuf,
    pub library_file: PathBuf,
    pub log_file: PathBuf,
    pub default_clips_dir: PathBuf,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathsInfo {
    pub data_dir: String,
    pub clips_dir: String,
    pub default_clips_dir: String,
    pub buffer_dir: String,
    pub log_file: String,
}

impl Paths {
    pub fn resolve() -> Self {
        let appdata = env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| env::temp_dir().join("Glint"));
        let local = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| env::temp_dir().join("Glint"));
        let profile = env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| appdata.clone());

        let data_dir = appdata.join("Glint");
        let local_root = local.join("Glint");
        let cache_dir = local_root.join("cache");
        let buffer_dir = local_root.join("buffer");
        let thumbs_dir = cache_dir.join("thumbs");
        let managed_bin_dir = local_root.join("bin");
        let default_clips_dir = profile.join("Videos").join("Glint");

        Self {
            config_file: data_dir.join("config.json"),
            library_file: data_dir.join("library.json"),
            log_file: data_dir.join("glint.log"),
            data_dir,
            cache_dir,
            buffer_dir,
            thumbs_dir,
            managed_bin_dir,
            default_clips_dir,
        }
    }

    pub fn ensure(&self) {
        for dir in [
            &self.data_dir,
            &self.cache_dir,
            &self.buffer_dir,
            &self.thumbs_dir,
            &self.managed_bin_dir,
        ] {
            let _ = fs::create_dir_all(dir);
        }
    }
}
