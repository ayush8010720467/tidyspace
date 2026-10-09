//! Cleanup rules: known locations of caches and leftovers, with a risk level.
//!
//! Rules are data (`rules/cleanup.json`), so they can be extended without code changes.
//! A rule matches either path patterns (`~` = home, `*` = any one path component) or
//! every folder with a given name (outermost match only).

use serde::{Deserialize, Serialize};

const BUILTIN: &str = include_str!("../rules/cleanup.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Risk {
    /// Rebuilt automatically; removing it loses nothing.
    Safe,
    /// Usually fine, but the user should glance at it.
    Review,
    /// Can hold irreplaceable data; never preselected.
    Careful,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub why: String,
    pub risk: Risk,
    /// TidySpace only points the user at it (e.g. the Trash, emptied from Finder).
    #[serde(default)]
    pub manual: bool,
    #[serde(default, skip_serializing)]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing)]
    pub dir_name: Option<String>,
    /// With `dir_name`: only match when the parent folder is a software project
    /// (so global installs like `~/.nvm/.../lib/node_modules` are left alone).
    #[serde(default, skip_serializing)]
    pub require_project_parent: bool,
    /// Skip matched folders whose name starts with one of these (e.g. Apple's own caches).
    #[serde(default, skip_serializing)]
    pub exclude_prefixes: Vec<String>,
}

#[derive(Deserialize)]
struct RulePack {
    version: u32,
    rules: Vec<Rule>,
}

impl Rule {
    /// A rule for suggestions computed in code rather than matched from the pack.
    pub fn synthetic(id: &str, name: &str, why: &str, risk: Risk) -> Rule {
        Rule {
            id: id.into(),
            name: name.into(),
            why: why.into(),
            risk,
            manual: false,
            paths: Vec::new(),
            dir_name: None,
            require_project_parent: false,
            exclude_prefixes: Vec::new(),
        }
    }
}

/// The rule pack shipped with the app. Earlier rules win when two match the same folder.
pub fn builtin() -> Vec<Rule> {
    let pack: RulePack = serde_json::from_str(BUILTIN).expect("built-in rule pack is valid JSON");
    debug_assert_eq!(pack.version, 1);
    pack.rules
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_pack_is_well_formed() {
        let rules = builtin();
        assert!(rules.len() > 10);
        let mut ids: Vec<_> = rules.iter().map(|r| r.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), rules.len(), "rule ids are unique");
        for r in &rules {
            assert!(r.paths.is_empty() != r.dir_name.is_none(), "{}: exactly one of paths / dirName", r.id);
            for p in &r.paths {
                assert!(p.starts_with("~/"), "{}: paths are home-relative", r.id);
                assert!(!p.contains(".."), "{}: no parent components", r.id);
            }
        }
    }
}
