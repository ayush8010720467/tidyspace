//! Path-based storage categories.
//!
//! A directory matches an exact path rule, a name rule, or inherits its parent's
//! category, so classification is O(1) per directory during the walk.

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
    AppData,
    Documents,
    Downloads,
    Media,
    Developer,
    Caches,
    Trash,
    Other,
}

impl Category {
    pub const ALL: [Category; 9] = [
        Category::Apps,
        Category::AppData,
        Category::Documents,
        Category::Downloads,
        Category::Media,
        Category::Developer,
        Category::Caches,
        Category::Trash,
        Category::Other,
    ];

    pub fn from_u8(v: u8) -> Category {
        Self::ALL.get(v as usize).copied().unwrap_or(Category::Other)
    }
}

/// Directory names that mark developer artifacts wherever they appear.
const DEV_DIR_NAMES: &[&str] = &["node_modules", ".venv", "venv", "DerivedData", ".gradle", ".next", ".turbo", "Pods"];

/// Chromium/Electron cache folders, found inside every Electron app's data folder
/// (Slack, Discord, Notion, VS Code, Chrome profiles…).
const CACHE_DIR_NAMES: &[&str] = &["Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "ShaderCache", "GrShaderCache", "CacheStorage", "CachedData"];

/// Files or folders that mark a software project's root folder.
pub const PROJECT_MARKERS: &[&str] = &[".git", "package.json", "Cargo.toml", "pyproject.toml", "go.mod", "pom.xml", "build.gradle", "Gemfile", "composer.json", "Package.swift"];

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
            ("Library/Application Support", AppData),
            ("Library/Containers", AppData),
            ("Library/Group Containers", AppData),
            ("Library/Mail", AppData),
            ("Library/Messages", AppData),
            ("Library/Preferences", AppData),
            ("Library/Saved Application State", AppData),
            ("Library/HTTPStorages", AppData),
            ("Library/WebKit", AppData),
            ("Library/Developer", Developer),
            ("Library/Android", Developer),
            ("Library/Containers/com.docker.docker", Developer),
            ("Library/Application Support/Google/AndroidStudio", Developer),
            ("Library/pnpm", Developer),
            (".android", Developer),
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
            (".cursor", Developer),
            (".vscode", Developer),
            ("go", Developer),
            ("Library/Caches", Caches),
            ("Library/Logs", Caches),
            (".cache", Caches),
            (".Trash", Trash),
        ];
        let mut rules: HashMap<PathBuf, Category> =
            home_rules.iter().map(|(rel, c)| (home.join(rel), *c)).collect();
        rules.insert(PathBuf::from("/Applications"), Apps);
        Classifier { rules }
    }

    /// Category of the directory at `path`, given its parent's category.
    /// Precedence: exact path rule, then name rules, then inheritance.
    pub fn classify(&self, path: &Path, name: &OsStr, parent: Category) -> Category {
        if let Some(c) = self.rules.get(path) {
            return *c;
        }
        let name = name.to_str().unwrap_or("");
        if DEV_DIR_NAMES.contains(&name) {
            return Category::Developer;
        }
        if parent == Category::Trash {
            return Category::Trash;
        }
        if CACHE_DIR_NAMES.contains(&name) && parent != Category::Developer {
            return Category::Caches;
        }
        // Library/Caches and Library/Logs inside app containers.
        if matches!(name, "Caches" | "Logs") && path.parent().and_then(Path::file_name) == Some(OsStr::new("Library")) {
            return Category::Caches;
        }
        parent
    }

    /// A folder that holds a software project is developer data, unless it already
    /// belongs somewhere more specific.
    pub fn project_root(&self, current: Category) -> Category {
        match current {
            Category::Other | Category::Documents | Category::Downloads => Category::Developer,
            c => c,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(path: &str, parent: Category) -> Category {
        let p = Path::new(path);
        Classifier::new(Path::new("/Users/me")).classify(p, p.file_name().unwrap(), parent)
    }

    #[test]
    fn exact_rules_match() {
        assert_eq!(classify("/Users/me/Downloads", Category::Other), Category::Downloads);
        assert_eq!(classify("/Users/me/Library/Caches", Category::Other), Category::Caches);
        assert_eq!(classify("/Applications", Category::Other), Category::Apps);
        assert_eq!(classify("/Users/me/Library/Application Support", Category::Other), Category::AppData);
    }

    #[test]
    fn specific_rule_beats_inheritance() {
        assert_eq!(
            classify("/Users/me/Library/Containers/com.docker.docker", Category::AppData),
            Category::Developer
        );
    }

    #[test]
    fn children_inherit() {
        assert_eq!(classify("/Users/me/Downloads/x", Category::Downloads), Category::Downloads);
        assert_eq!(classify("/Users/me/Library/Keychains", Category::Other), Category::Other);
    }

    #[test]
    fn name_rules() {
        assert_eq!(classify("/Users/me/Documents/app/node_modules", Category::Documents), Category::Developer);
        assert_eq!(classify("/Users/me/Library/Application Support/Slack/Cache", Category::AppData), Category::Caches);
        assert_eq!(
            classify("/Users/me/Library/Containers/com.x/Data/Library/Caches", Category::AppData),
            Category::Caches
        );
        // Caches inside the Trash are still Trash.
        assert_eq!(classify("/Users/me/.Trash/old/Cache", Category::Trash), Category::Trash);
    }

    #[test]
    fn project_roots_become_developer() {
        let c = Classifier::new(Path::new("/Users/me"));
        assert_eq!(c.project_root(Category::Other), Category::Developer);
        assert_eq!(c.project_root(Category::Documents), Category::Developer);
        assert_eq!(c.project_root(Category::AppData), Category::AppData);
    }
}
