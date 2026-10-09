//! The last line of defense before anything is moved to the Trash.
//!
//! Every removal goes through [`check_removable`], whatever the UI asked for. It is
//! deliberately conservative: a false "no" costs the user a few megabytes, a false
//! "yes" can cost them their data.

use crate::platform::PlatformApi;
use std::path::{Component, Path};

/// Folders that must never be removed themselves (their contents may be).
const HOME_KEEP: &[&str] = &[
    "",
    "Applications",
    "Desktop",
    "Documents",
    "Downloads",
    "Movies",
    "Music",
    "Pictures",
    "Public",
    "Library",
    "Library/Application Support",
    "Library/Caches",
    "Library/Containers",
    "Library/Group Containers",
    "Library/Logs",
    "Library/Developer",
    ".Trash",
];

/// Home-relative trees that are off limits entirely.
const HOME_DENY: &[&str] = &[
    "Library/Keychains",
    "Library/Mobile Documents",
    "Library/CloudStorage",
    "Library/Preferences",
    "Library/Mail",
    "Library/Messages",
    "Library/Accounts",
    "Library/Cookies",
    "Library/Application Support/AddressBook",
    "Library/Application Support/CallHistoryDB",
    "Library/Application Support/com.apple.TCC",
    "Library/Application Support/si.tidyspace.app",
    ".ssh",
    ".gnupg",
    ".Trash",
];

/// Library packages whose insides must not be touched piecemeal (the whole package may go).
const LIBRARY_PACKAGES: &[&str] = &["photoslibrary", "musiclibrary", "tvlibrary", "photolibrary", "aplibrary", "fcpbundle"];

/// Code bundles: removing a file inside one breaks it, wherever it lives.
const CODE_BUNDLES: &[&str] = &["app", "framework", "bundle", "plugin", "appex", "xpc", "kext", "prefPane", "qlgenerator", "mdimporter"];

/// `Ok` if `path` may be moved to the Trash; otherwise the reason it may not.
pub fn check_removable(path: &Path, home: &Path, platform: &dyn PlatformApi) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Not an absolute path".into());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("Path contains . or ..".into());
    }

    if let Ok(rel) = path.strip_prefix(home) {
        let rel_str = rel.to_string_lossy();
        if HOME_KEEP.contains(&rel_str.as_ref()) {
            return Err("This is a standard folder; only its contents can be removed".into());
        }
        if let Some(d) = HOME_DENY.iter().find(|d| rel.starts_with(d)) {
            return Err(format!("~/{d} is protected"));
        }
        if rel.components().any(|c| c.as_os_str() == ".git") {
            return Err("Inside a git repository's internals".into());
        }
    } else if let Ok(rel) = path.strip_prefix("/Applications") {
        let app = rel.components().next().ok_or("This is the Applications folder itself")?;
        let app_path = Path::new("/Applications").join(app);
        if app_path.extension().is_some_and(|e| e == "app")
            && platform.bundle_identifier(&app_path).is_some_and(|id| id.starts_with("com.apple."))
        {
            return Err("Apple apps are part of macOS".into());
        }
    } else {
        return Err("Outside your home folder and Applications".into());
    }

    let ext_in = |list: &[&str], p: &Path| p.extension().and_then(|e| e.to_str()).is_some_and(|e| list.contains(&e));
    // Inside an app, framework or plugin: the bundle would stop working.
    if path.ancestors().skip(1).any(|a| ext_in(CODE_BUNDLES, a)) {
        return Err("Inside an app or plugin; remove the whole item instead".into());
    }
    // Inside a Photos/Music library: the library's own database would break.
    if path.ancestors().skip(1).any(|a| ext_in(LIBRARY_PACKAGES, a)) {
        return Err("Inside a Photos or Music library; manage it from that app".into());
    }

    if platform.is_system_protected(path) {
        return Err("macOS protects this item".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Fake;
    impl PlatformApi for Fake {
        fn volume_info(&self, _: &Path) -> crate::Result<crate::VolumeInfo> {
            Err(crate::Error::Unsupported)
        }
        fn bundle_identifier(&self, app: &Path) -> Option<String> {
            app.ends_with("Safari.app").then(|| "com.apple.Safari".into())
        }
        fn is_system_protected(&self, path: &Path) -> bool {
            path.ends_with("locked")
        }
    }

    fn check(p: &str) -> Result<(), String> {
        check_removable(&PathBuf::from(p), Path::new("/Users/me"), &Fake)
    }

    #[test]
    fn allows_ordinary_items() {
        for p in [
            "/Users/me/Downloads/old.dmg",
            "/Users/me/Library/Caches/com.spotify.client",
            "/Users/me/Projects/site/node_modules",
            "/Users/me/Projects/site",
            "/Applications/Slack.app",
            "/Users/me/Pictures/Old Photos.photoslibrary",
        ] {
            assert_eq!(check(p), Ok(()), "{p}");
        }
    }

    #[test]
    fn refuses_system_and_outside_paths() {
        for p in ["/System/Library", "/usr/local/bin/x", "/Library/Caches/x", "/private/var/x", "/Volumes/Backup/x", "/"] {
            assert!(check(p).is_err(), "{p}");
        }
    }

    #[test]
    fn refuses_traversal_and_relative_paths() {
        for p in ["/Users/me/Downloads/../../../System", "/Users/me/./Library", "Downloads/x", ""] {
            assert!(check(p).is_err(), "{p}");
        }
    }

    #[test]
    fn refuses_standard_folders_themselves() {
        for p in ["/Users/me", "/Users/me/Documents", "/Users/me/Library", "/Users/me/Library/Caches", "/Applications"] {
            assert!(check(p).is_err(), "{p}");
        }
    }

    #[test]
    fn refuses_protected_trees() {
        for p in [
            "/Users/me/Library/Keychains/login.keychain-db",
            "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/a",
            "/Users/me/.ssh/id_ed25519",
            "/Users/me/.Trash/x",
            "/Users/me/Projects/site/.git/objects",
            "/Users/me/Pictures/Photos Library.photoslibrary/originals",
            "/Users/me/Library/Application Support/si.tidyspace.app/index.db",
        ] {
            assert!(check(p).is_err(), "{p}");
        }
    }

    #[test]
    fn refuses_apple_apps_and_bundle_internals_anywhere() {
        assert!(check("/Applications/Safari.app").is_err());
        assert!(check("/Applications/Slack.app/Contents/Resources").is_err());
        assert!(check("/Users/me/Downloads/Visual Studio Code.app/Contents/Frameworks/Electron Framework.framework/Electron").is_err());
        assert!(check("/Users/me/Library/Application Support/X/Plugin.bundle/Contents/MacOS/x").is_err());
        // The whole bundle is fine.
        assert_eq!(check("/Users/me/Downloads/Visual Studio Code.app"), Ok(()));
    }

    #[test]
    fn refuses_os_protected_items() {
        assert!(check("/Users/me/Downloads/locked").is_err());
    }
}
