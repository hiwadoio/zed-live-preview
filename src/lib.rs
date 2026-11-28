use std::fs;
use zed_extension_api::{self as zed, LanguageServerId, Result, Worktree};

struct LivePreviewExtension {
    cached_binary: Option<String>,
}

impl LivePreviewExtension {
    fn binary_path(&mut self, id: &LanguageServerId) -> Result<String> {
        if let Some(path) = &self.cached_binary {
            if fs::metadata(path).map_or(false, |metadata| metadata.is_file()) {
                return Ok(path.clone());
            }
        }

        zed::set_language_server_installation_status(
            id,
            &zed::LanguageServerInstallationStatus::CheckingForUpdate,
        );
        let release = zed::latest_github_release(
            "hiwadoio/zed-live-preview",
            zed::GithubReleaseOptions {
                require_assets: true,
                pre_release: false,
            },
        )?;
        let (os, arch) = zed::current_platform();
        let target = match (os, arch) {
            (zed::Os::Windows, zed::Architecture::X8664) => "x86_64-pc-windows-msvc.exe",
            (zed::Os::Mac, zed::Architecture::X8664) => "x86_64-apple-darwin",
            (zed::Os::Mac, zed::Architecture::Aarch64) => "aarch64-apple-darwin",
            (zed::Os::Linux, zed::Architecture::X8664) => "x86_64-unknown-linux-gnu",
            (zed::Os::Linux, zed::Architecture::Aarch64) => "aarch64-unknown-linux-gnu",
            _ => return Err(format!("Live Preview does not support {os:?} {arch:?} yet")),
        };
        let asset_name = format!("live-preview-{target}");
        let asset = release
            .assets
            .iter()
            .find(|asset| asset.name == asset_name)
            .ok_or_else(|| {
                format!(
                    "Release {} has no asset named {asset_name}",
                    release.version
                )
            })?;

        let executable = if matches!(os, zed::Os::Windows) {
            "live-preview-lsp.exe"
        } else {
            "live-preview-lsp"
        };
        let version_dir = format!("live-preview-{}", release.version);
        fs::create_dir_all(&version_dir)
            .map_err(|error| format!("Could not create {version_dir}: {error}"))?;
        let path = format!("{version_dir}/{executable}");
        if !fs::metadata(&path).map_or(false, |metadata| metadata.is_file()) {
            zed::set_language_server_installation_status(
                id,
                &zed::LanguageServerInstallationStatus::Downloading,
            );
            zed::download_file(
                &asset.download_url,
                &path,
                zed::DownloadedFileType::Uncompressed,
            )
            .map_err(|error| format!("Could not download {asset_name}: {error}"))?;
            if !matches!(os, zed::Os::Windows) {
                zed::make_file_executable(&path)?;
            }
        }
        self.cached_binary = Some(path.clone());
        Ok(path)
    }
}

impl zed::Extension for LivePreviewExtension {
    fn new() -> Self {
        Self {
            cached_binary: None,
        }
    }

    fn language_server_command(
        &mut self,
        id: &LanguageServerId,
        _worktree: &Worktree,
    ) -> Result<zed::Command> {
        Ok(zed::Command {
            command: self.binary_path(id)?,
            args: vec![],
            env: Default::default(),
        })
    }
}

zed::register_extension!(LivePreviewExtension);
