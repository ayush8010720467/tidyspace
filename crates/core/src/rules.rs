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
    #[serde(default, skip_serializing)]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing)]
    pub dir_name: Option<String>,
}

#[derive(Deserialize)]
struct RulePack {
    version: u32,
    rules: Vec<Rule>,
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
