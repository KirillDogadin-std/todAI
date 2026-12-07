//! XDG directory lookups shared by the window, the CLI and the server.

use std::path::PathBuf;

/// `path` with its directory's symlinks resolved, as file watchers report
/// it: macOS names files by their real path (`/private/var/...` for
/// `/var/...`), so a watcher comparing against the path it was given would
/// miss every change. The file itself need not exist; a directory that
/// doesn't exist leaves the path as it is.
pub fn resolved(path: &std::path::Path) -> PathBuf {
    match (path.parent().and_then(|d| std::fs::canonicalize(d).ok()), path.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => path.to_owned(),
    }
}

/// `$XDG_CONFIG_HOME/todai`, for user preferences.
pub fn config_dir() -> Option<PathBuf> {
    xdg_dir("XDG_CONFIG_HOME", ".config", "APPDATA")
}

/// `$XDG_STATE_HOME/todai`, for session, log and server files.
pub fn state_dir() -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state", "LOCALAPPDATA")
}

/// `$var/todai`, or `$HOME/fallback/todai`, or (Windows, which has no
/// `HOME`) `%windows%\todai`.
fn xdg_dir(var: &str, fallback: &str, windows: &str) -> Option<PathBuf> {
    let base = std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
        .or_else(|| std::env::var_os(windows).map(PathBuf::from))?;
    Some(base.join("todai"))
}

/// `state_dir()/server`: the local server's token, registry and address.
pub fn server_dir() -> Option<PathBuf> {
    Some(state_dir()?.join("server"))
}

/// The address and token a local server left in `dir` (see `server_dir`),
/// if one has run there. The address may be stale; check before trusting it.
pub fn local_server(dir: &std::path::Path) -> Option<(std::net::SocketAddr, String)> {
    let addr = std::fs::read_to_string(dir.join("addr")).ok()?.trim().parse().ok()?;
    let token = std::fs::read_to_string(dir.join("token")).ok()?.trim().to_owned();
    Some((addr, token))
}

#[cfg(all(test, unix))]
mod tests {
    use super::resolved;

    #[test]
    fn resolved_follows_the_directory_not_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let want = std::fs::canonicalize(&real).unwrap().join("b.jsonl");
        assert_eq!(resolved(&link.join("b.jsonl")), want, "the file need not exist");
        let missing = tmp.path().join("nope/b.jsonl");
        assert_eq!(resolved(&missing), missing, "an unknown directory is left alone");
    }
}
