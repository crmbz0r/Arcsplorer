//! Looking for a newer release on GitHub, and putting it in place of the running program.
//!
//! A running .exe can't be overwritten on Windows, but it can be renamed. So the update is
//! downloaded next to the program, the running one is renamed to `.old`, the new one takes its
//! name and is started, and this one closes. The next start removes the `.old` file.

use std::path::{Path, PathBuf};

use serde::Deserialize;

const REPO: &str = "crmbz0r/Arcsplorer";
/// The release asset that holds the bare program.
const ASSET: &str = "arcsplorer.exe";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// Where the program itself can be downloaded, with its size.
    pub exe: Option<(String, u64)>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}
#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// "v1.2.3" or "1.2.3" -> (1, 2, 3); anything after the numbers is ignored.
fn parse(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.trim().trim_start_matches('v').split(['.', '-', '+']).map(|p| p.parse::<u32>());
    Some((parts.next()?.ok()?, parts.next()?.ok()?, parts.next().and_then(|p| p.ok()).unwrap_or(0)))
}

pub fn is_newer(found: &str, have: &str) -> bool {
    matches!((parse(found), parse(have)), (Some(a), Some(b)) if a > b)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .user_agent(format!("Arcsplorer/{}", current()))
        .build()
        .into()
}

/// The newest release, if it is newer than this program.
pub fn check() -> Result<Option<Release>, String> {
    check_in(REPO)
}

fn check_in(repo: &str) -> Result<Option<Release>, String> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut resp = agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => "no release was found (a private repository can't be checked)".to_owned(),
            e => format!("GitHub could not be reached: {e}"),
        })?;
    let r: ApiRelease = resp.body_mut().read_json().map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    if !is_newer(&r.tag_name, current()) {
        return Ok(None);
    }
    let exe = r.assets.iter().find(|a| a.name.eq_ignore_ascii_case(ASSET)).map(|a| (a.browser_download_url.clone(), a.size));
    Ok(Some(Release { version: r.tag_name.trim_start_matches('v').to_owned(), page: r.html_url, exe }))
}

fn old_path(exe: &Path) -> PathBuf {
    exe.with_extension("exe.old")
}

/// Downloads the new program and puts it in place of this one. Returns its path, to be started.
pub fn install(r: &Release) -> Result<PathBuf, String> {
    let Some((url, size)) = &r.exe else {
        return Err("this release has no arcsplorer.exe to download; get it from the release page".into());
    };
    let mut resp = agent().get(url).call().map_err(|e| format!("download failed: {e}"))?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(256 << 20)
        .read_to_vec()
        .map_err(|e| format!("download failed: {e}"))?;
    if bytes.len() as u64 != *size || !bytes.starts_with(b"MZ") {
        return Err("the download is incomplete or not a program; nothing was changed".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("exe.new");
    std::fs::write(&new, &bytes).map_err(|e| format!("can't write next to the program: {e}"))?;
    let old = old_path(&exe);
    let _ = std::fs::remove_file(&old);
    if let Err(e) = std::fs::rename(&exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(format!("can't move the running program aside: {e}"));
    }
    if let Err(e) = std::fs::rename(&new, &exe) {
        // Put the old one back, so there is always a program to start.
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&new);
        return Err(format!("can't put the new program in place: {e}"));
    }
    Ok(exe)
}

/// After an update: the previous program, once it has closed, is removed.
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    let old = old_path(&exe);
    if !old.exists() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..50 {
            if std::fs::remove_file(&old).is_ok() || !old.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("v0.1.2", "0.1.1"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.1.1", "0.1.1"));
        assert!(!is_newer("v0.1.0", "0.1.1"));
        assert!(!is_newer("nightly", "0.1.1"));
    }

    /// Asks the real GitHub: `cargo test live_check -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_check() {
        println!("{:?}", check());
        // A public repository with releases: the answer is read the same way.
        let r = check_in("softprops/action-gh-release").unwrap().unwrap();
        println!("{r:?}");
        assert!(r.page.starts_with("https://github.com/"));
    }
}
