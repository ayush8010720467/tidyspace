//! Path-based storage categories.
//!
//! A directory either matches a rule exactly or inherits its parent's category,
//! so classification is O(1) per directory during the walk.

use serde::Serialize;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The order here is the chart's fixed color order. Don't reorder casually: a
/// category's color must stay the same everywhere and across releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum Category {
    Apps = 0,
    Documents,
    Downloads,
    Media,
    Developer,
    Caches,
    MailBackups,
    Trash,
    Other,
}

impl Category {
    pub const ALL: [Category; 9] = [
        Category::Apps,
        Category::Documents,
        Category::Downloads,
        Category::Media,
        Category::Developer,
        Category::Caches,
        Category::MailBackups,
        Category::Trash,
        Category::Other,
    ];

    pub fn from_u8(v: u8) -> Category {
        Self::ALL.get(v as usize).copied().unwrap_or(Category::Other)
    }
}

/// Directory names that mark developer artifacts wherever they appear.
const DEV_DIR_NAMES: &[&str] = &["node_modules", ".venv", "DerivedData", ".gradle", ".next", ".turbo"];

pub struct Classifier {
    rules: HashMap<PathBuf, Category>,
}

impl Classifier {
    pub fn new(home: &Path) -> Self {
        use Category::*;
        let home_rules: &[(&str, Category)] = &[
            ("Applications", Apps),
            ("Documents", Documents),
            ("Desktop", Documents),
            ("Library/Mobile Documents", Documents),
            ("Downloads", Downloads),
            ("Pictures", Media),
            ("Movies", Media),
            ("Music", Media),
            ("Library/Developer", Developer),
            ("Library/Containers/com.docker.docker", Developer),
            ("Library/pnpm", Developer),
            (".cargo", Developer),
            (".rustup", Developer),
            (".npm", Developer),
            (".pnpm-store", Developer),
            (".nvm", Developer),
            (".pyenv", Developer),
            (".conda", Developer),
            ("miniconda3", Developer),
            ("anaconda3", Developer),
            (".m2", Developer),
            (".docker", Developer),
            ("go/pkg", Developer),
            ("Library/Caches", Caches),
            ("Library/Logs", Caches),
            (".cache", Caches),
            ("Library/Mail", MailBackups),
            ("Library/Messages", MailBackups),
            ("Library/Application Support/MobileSync", MailBackups),
            (".Trash", Trash),
        ];
        let mut rules: HashMap<PathBuf, Category> =
            home_rules.iter().map(|(rel, c)| (home.join(rel), *c)).collect();
        rules.insert(PathBuf::from("/Applications"), Apps);
        Classifier { rules }
    }

    pub fn classify(&self, path: &Path, name: &OsStr, parent: Category) -> Category {
        if name.to_str().is_some_and(|n| DEV_DIR_NAMES.contains(&n)) {
            return Category::Developer;
        }
        if parent != Category::Other {
            return parent;
        }
        self.rules.get(path).copied().unwrap_or(Category::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c() -> Classifier {
        Classifier::new(Path::new("/Users/me"))
    }

    fn classify(path: &str, parent: Category) -> Category {
        let p = Path::new(path);
        c().classify(p, p.file_name().unwrap(), parent)
    }

    #[test]
    fn exact_rules_match() {
        assert_eq!(classify("/Users/me/Downloads", Category::Other), Category::Downloads);
        assert_eq!(classify("/Users/me/Library/Caches", Category::Other), Category::Caches);
        assert_eq!(classify("/Applications", Category::Other), Category::Apps);
    }

    #[test]
    fn children_inherit() {
        assert_eq!(classify("/Users/me/Downloads/x", Category::Downloads), Category::Downloads);
        assert_eq!(classify("/Users/me/Library/Preferences", Category::Other), Category::Other);
    }

    #[test]
    fn node_modules_is_developer_anywhere() {
        assert_eq!(classify("/Users/me/Documents/app/node_modules", Category::Documents), Category::Developer);
    }
}
