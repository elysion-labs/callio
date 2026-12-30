//! Newer versions of the app: the offer of the latest release on GitHub, its download
//! and its installation. The release's manifest is signed, and it carries the size and the
//! SHA-256 of every package.

use std::{
    fs::File,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
};

use nsh_core::{platform::HttpRequest, prelude::*};
use nsh_updater::{Available, Config, Download};
use serde::Deserialize;

/// What changed in each version, the newest first. Changesets writes it.
pub(crate) const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");
/// What the app knows about newer versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Search {
    /// It did not look, such as the build of a developer.
    Never,
    Runs,
    /// It got an answer.
    Done,
    Failed,
}

/// Small enough to show progress, large enough to need few requests.
const PART: u64 = 2 * 1024 * 1024;
/// For each part, since a phone may change its network meanwhile.
const ATTEMPTS: u32 = 3;

/// A version in [`CHANGELOG`] and what changed in it.
pub(crate) fn changes(changelog: &str) -> impl Iterator<Item = (&str, &str)> {
    let versions = changelog.split("\n## ").skip(1);
    versions.filter_map(|part| {
        let (version, notes) = part.split_once('\n')?;
        Some((version.trim(), notes.trim()))
    })
}

/// Where updates come from. `nsh.json` says it, for the packages too.
fn source() -> Result<Config, String> {
    #[derive(Deserialize)]
    struct App {
        id: String,
        updater: Updater,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Updater {
        github: Option<String>,
        url: Option<String>,
        public_key: String,
    }
    let app: App =
        serde_json::from_str(include_str!("../nsh.json")).map_err(|error| error.to_string())?;
    let mut config = Config::default();
    config.id = app.id;
    env!("CARGO_PKG_VERSION").clone_into(&mut config.version);
    config.github = app.updater.github;
    config.url = app.updater.url;
    config.public_key = Some(app.updater.public_key);
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}

/// The newer version for this device, if there is one.
pub(crate) async fn check() -> Result<Option<Available>, String> {
    let source = source()?;
    let manifest = get(&source.manifest_url()).await?;
    let signature = match source.signature_url() {
        Some(url) => Some(get(&url).await?),
        None => None,
    };
    source
        .check(&manifest, signature.as_deref(), &nsh_updater::platform())
        .map_err(|error| error.to_string())
}

async fn get(url: &str) -> Result<Vec<u8>, String> {
    let request = HttpRequest::get(url).header("Cache-Control", "no-cache");
    let response = fetch(request).await?;
    if !response.ok() {
        return Err(format!("{url}: HTTP {}", response.status()));
    }
    Ok(response.body)
}

/// The package of `offer`: the file that an earlier download left, if nothing happened to
/// it since, or a new download like [`download`].
pub(crate) async fn package(
    left: Option<PathBuf>,
    offer: Available,
    progress: impl Fn(f32),
) -> Result<PathBuf, String> {
    if let Some(file) = left {
        let checked = offer.clone();
        let whole = background(async move { check_file(&file, &checked).map(|()| file) }).await;
        match whole {
            Ok(Ok(file)) => return Ok(file),
            Ok(Err(error)) => tracing::warn!("the update has to come again: {error}"),
            Err(error) => tracing::warn!("the update was not checked: {error}"),
        }
    }
    download(offer, progress).await
}

/// Whether the file still is the package of `offer`.
fn check_file(file: &Path, offer: &Available) -> Result<(), nsh_updater::Error> {
    let mut check = check_of(offer);
    let mut file = File::open(file)?;
    let mut part = vec![0; 64 * 1024];
    loop {
        match file.read(&mut part)? {
            0 => return check.finish(),
            length => check.update(&part[..length])?,
        };
    }
}

/// Compares bytes with the size and the SHA-256 that the manifest names.
fn check_of(offer: &Available) -> Download {
    Download::new(offer.sha256.as_deref().unwrap_or_default(), offer.size)
}

/// Gets the package of `offer` in parts and checks it. `progress` hears the share of it
/// that has arrived, from 0 to 1.
async fn download(offer: Available, progress: impl Fn(f32)) -> Result<PathBuf, String> {
    let size = offer.size.ok_or("the manifest says no size")?;
    let folder = nsh_core::cache_dir()
        .ok_or("there is no cache")?
        .join("updates");
    let mut package = Vec::new();
    let mut failures = 0;
    while (package.len() as u64) < size {
        let from = package.len() as u64;
        match part(&offer.url, from..(from + PART).min(size), size).await {
            Ok((true, bytes)) => package.extend(bytes),
            // The server sent all of it.
            Ok((false, bytes)) => package = bytes,
            Err(error) => {
                failures += 1;
                if failures == ATTEMPTS {
                    return Err(error);
                }
                tracing::warn!("a part of the update did not arrive: {error}");
                continue;
            }
        }
        failures = 0;
        #[expect(clippy::cast_precision_loss, reason = "only to be shown")]
        progress((package.len() as f32 / size as f32).min(1.0));
    }
    background(async move { keep(&folder, &package, &offer).map_err(|error| error.to_string()) })
        .await
        .map_err(|error| error.to_string())?
}

/// The next bytes of `asked`, and whether they are only a part of the whole.
async fn part(url: &str, asked: Range<u64>, size: u64) -> Result<(bool, Vec<u8>), String> {
    let range = format!("bytes={}-{}", asked.start, asked.end - 1);
    let response = fetch(HttpRequest::get(url).header("Range", range)).await?;
    let is_part = accept(response.status(), response.body.len() as u64, &asked, size)?;
    Ok((is_part, response.body))
}

/// Whether an answer of this length is only a part. Refuses what brings nothing further,
/// or the download would never end.
fn accept(status: u16, length: u64, asked: &Range<u64>, size: u64) -> Result<bool, String> {
    match status {
        206 if (1..=asked.end - asked.start).contains(&length) => Ok(true),
        200 if length == size => Ok(false),
        _ => Err(format!("HTTP {status} with {length} bytes")),
    }
}

/// Writes the package, if it is the one that the manifest names.
fn keep(folder: &Path, package: &[u8], offer: &Available) -> Result<PathBuf, nsh_updater::Error> {
    let mut check = check_of(offer);
    check.update(package)?;
    check.finish()?;
    // What an earlier update left.
    let _ = std::fs::remove_dir_all(folder);
    std::fs::create_dir_all(folder)?;
    let kind = if cfg!(target_os = "android") {
        "apk"
    } else if cfg!(windows) {
        "zip"
    } else {
        "tar.gz"
    };
    let file = folder.join(format!("callio.{kind}"));
    std::fs::write(&file, package)?;
    Ok(file)
}

#[cfg(target_os = "android")]
pub(crate) use android::{install, installs, is_packaged};
#[cfg(not(target_os = "android"))]
pub(crate) use desktop::{install, installs, is_packaged};

#[cfg(not(target_os = "android"))]
mod desktop {
    use std::path::Path;

    use nsh_core::element::desktop::restart;
    use nsh_updater::{Available, install::Installation};

    use super::{background, source};

    /// The app in its folder, if `nsh package` made it.
    fn installation() -> Option<Installation> {
        let program = std::env::current_exe().ok()?;
        let config = Path::new("nsh/assets").join(nsh_updater::CONFIG_ASSET);
        let config = std::fs::read(program.parent()?.join(config)).ok()?;
        Installation::current(&source().ok()?.id, &config)
    }

    /// Whether this is a package, not a build of a developer.
    pub(crate) fn is_packaged() -> bool {
        let installation = installation();
        if let Some(installation) = &installation {
            // Windows keeps the old program until it ended.
            installation.remove_leftovers();
        }
        installation.is_some()
    }

    /// Whether the app may replace itself where it is.
    pub(crate) fn installs() -> bool {
        installation().is_some_and(|installation| installation.can_install())
    }

    /// Replaces the app and starts it again.
    pub(crate) async fn install(package: &Path, _: &Available) -> Result<(), String> {
        let package = package.to_owned();
        background(async move {
            let installation = installation().ok_or("this is not a package")?;
            let installed = installation.install(&package);
            installed.map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())??;
        restart();
        Ok(())
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::path::Path;

    use nsh_updater::{Available, apk::stage_apk};

    use super::background;
    use crate::platform;

    /// Whether this is a package, not a build of a developer.
    pub(crate) fn is_packaged() -> bool {
        !cfg!(debug_assertions)
    }

    pub(crate) fn installs() -> bool {
        true
    }

    /// Opens the system's installer, which asks the user and ends the app.
    pub(crate) async fn install(package: &Path, offer: &Available) -> Result<(), String> {
        let folder = platform::packages_folder().ok_or("there is no folder for packages")?;
        let (package, offer) = (package.to_owned(), offer.clone());
        let staged = background(async move {
            let sha256 = offer.sha256.as_deref().unwrap_or_default();
            stage_apk(&package, &folder, sha256, offer.size).map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())??;
        if platform::open_installer(&staged) {
            Ok(())
        } else {
            Err("the installer does not open".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changelog_splits_into_versions() {
        let changelog = "# 更新日志\n\n## 0.2.0\n\n### 新功能\n\n- 一\n\n## 0.1.0\n\n- 二\n";
        let all: Vec<_> = changes(changelog).collect();
        assert_eq!(all, [("0.2.0", "### 新功能\n\n- 一"), ("0.1.0", "- 二")]);
        assert_eq!(changes("# 更新日志\n").count(), 0);
    }

    #[test]
    fn every_answer_brings_the_download_further() {
        let answer = |status, length| accept(status, length, &(2..6), 7).ok();
        assert_eq!(answer(206, 4), Some(true));
        assert_eq!(answer(206, 1), Some(true), "less than asked is still more");
        assert_eq!(answer(200, 7), Some(false));
        for (status, length) in [(206, 0), (206, 5), (200, 0), (200, 3), (200, 8), (404, 4)] {
            assert_eq!(answer(status, length), None, "{status} with {length}");
        }
    }

    #[test]
    fn updates_need_a_signature() {
        let source = source().unwrap();
        assert!(source.manifest_url().starts_with("https://github.com/"));
        let manifest = br#"{"version":"99.0.0","platforms":{}}"#;
        let platform = nsh_updater::platform();
        assert!(source.check(manifest, None, &platform).is_err());
        assert!(source.check(manifest, Some(b"AAAA"), &platform).is_err());
    }

    #[test]
    fn only_the_announced_package_is_kept() {
        let folder = std::env::temp_dir().join(format!("callio-update-{}", std::process::id()));
        let mut offer = Available::default();
        offer.sha256 = Some(nsh_updater::sha256(b"package"));
        offer.size = Some(7);
        assert!(keep(&folder, b"another", &offer).is_err());
        assert!(!folder.exists());
        let file = keep(&folder, b"package", &offer).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"package");

        // It may wait for days until the user installs it.
        assert!(check_file(&file, &offer).is_ok());
        for broken in [&b"pack"[..], b"packagf", b"packages", b""] {
            std::fs::write(&file, broken).unwrap();
            assert!(check_file(&file, &offer).is_err(), "{broken:?}");
        }
        std::fs::remove_file(&file).unwrap();
        assert!(check_file(&file, &offer).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
