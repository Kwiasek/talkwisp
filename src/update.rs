//! Looks for a newer release on GitHub and, for an installed Windows copy, installs it.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const SUMS: &str = "SHA256SUMS.txt";
const LIMIT: usize = 300 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Unknown,
    Checking,
    Latest,
    Found(Release),
    /// Download progress in percent.
    Loading(u8),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// Addresses of the installer and the checksums.
    files: Option<(String, String)>,
}

impl Release {
    /// Whether this copy can replace itself: only one made by the installer.
    pub fn installable(&self) -> bool {
        self.files.is_some() && cfg!(windows) && uninstaller().is_some_and(|p| p.exists())
    }
}

fn uninstaller() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("unins000.exe"))
}

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

fn number(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(out)
}

fn newer(answer: Answer, now: &str) -> Option<Release> {
    let version = answer.tag_name.trim_start_matches('v').to_string();
    if number(&version)? <= number(now)? {
        return None;
    }
    let file = |name: &str| {
        let a = answer.assets.iter().find(|a| a.name == name)?;
        a.browser_download_url.starts_with(&format!("{REPOSITORY}/releases/")).then(|| a.browser_download_url.clone())
    };
    let files = file(&setup_name(&version)).zip(file(SUMS));
    Some(Release { page: format!("{REPOSITORY}/releases/tag/v{version}"), version, files })
}

fn setup_name(version: &str) -> String {
    format!("Talkwisp-{version}-setup.exe")
}

/// The checksum of `name` in the output of `sha256sum`.
fn expected<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|l| {
        let (sum, file) = l.split_once(char::is_whitespace)?;
        (file.trim_start_matches([' ', '*']) == name).then_some(sum)
    })
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Talkwisp/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(10))
        .read_timeout(std::time::Duration::from_secs(30))
        .build()?)
}

/// `None` when this is the newest version.
pub async fn check() -> Result<Option<Release>> {
    let url = REPOSITORY.replace("https://github.com/", "https://api.github.com/repos/") + "/releases/latest";
    let answer = client()?.get(url).send().await?;
    // There is no release yet.
    if answer.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let text = answer.error_for_status()?.text().await?;
    Ok(newer(serde_json::from_str(&text)?, VERSION))
}

/// Downloads the installer, verifies it and starts it. The program should close right after.
pub async fn install(release: &Release, progress: impl Fn(u8)) -> Result<()> {
    let (setup, sums) = release.files.as_ref().context("the release has no installer")?;
    let client = client()?;
    let sums = client.get(sums).send().await?.error_for_status()?.text().await?;
    let name = setup_name(&release.version);
    let expected = expected(&sums, &name).context("the release has no checksum")?;

    let mut answer = client.get(setup).send().await?.error_for_status()?;
    let size = answer.content_length().unwrap_or(0).max(1);
    let mut data = Vec::new();
    let mut shown = 0;
    while let Some(part) = answer.chunk().await? {
        data.extend_from_slice(&part);
        if data.len() > LIMIT {
            bail!("the file is too large");
        }
        let now = (data.len() as u64 * 100 / size).min(100) as u8;
        if now != shown {
            shown = now;
            progress(now);
        }
    }
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if !sum.eq_ignore_ascii_case(expected) {
        bail!("the checksum does not match");
    }
    let dir = std::env::temp_dir().join(format!("talkwisp-update-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    std::fs::write(&path, data)?;
    std::process::Command::new(path).args(["/SILENT", "/NORESTART", "/RELAUNCH"]).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str, base: &str) -> Answer {
        let asset = |name: &str| Asset { name: name.into(), browser_download_url: format!("{base}/{name}") };
        Answer { tag_name: tag.into(), assets: vec![asset(&setup_name("1.10.0")), asset(SUMS)] }
    }

    #[test]
    fn only_newer_releases_from_our_repository() {
        let ours = format!("{REPOSITORY}/releases/download/v1.10.0");
        let r = newer(answer("v1.10.0", &ours), "1.9.3").unwrap();
        assert_eq!((r.version.as_str(), r.files.is_some()), ("1.10.0", true));
        assert_eq!(newer(answer("v1.10.0", &ours), "1.10.0"), None);
        assert_eq!(newer(answer("v1.10.0", &ours), "2.0.0"), None);
        assert_eq!(newer(answer("nightly", &ours), "1.0.0"), None);
        assert!(newer(answer("v1.10.0", "https://example.com"), "1.0.0").unwrap().files.is_none());
    }

    #[test]
    fn checksum_belongs_to_the_exact_file() {
        let sums = "aa  Talkwisp-1.0.0-setup.exe.old\nbb *Talkwisp-1.0.0-setup.exe\n";
        assert_eq!(expected(sums, "Talkwisp-1.0.0-setup.exe"), Some("bb"));
        assert_eq!(expected(sums, "other"), None);
    }
}
