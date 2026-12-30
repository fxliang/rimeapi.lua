//! Only a short catalog is sent initially; bodies require an exact catalog read.
use crate::workspace::read_text;
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub struct Skill {
    pub path: PathBuf,
    description: String,
}

pub fn catalog(runtime: &Path, extra: &[PathBuf]) -> Result<BTreeMap<String, Skill>> {
    let mut candidates = extra.to_vec();
    for name in [
        "rime-assistant",
        "rime-workflow",
        "rime-schema",
        "rime-gears",
        "rime-spelling-algebra",
        "rime-lua",
        "rime-schema-edit",
        "schema-tester",
    ] {
        for root in ["skills", "agent-skills/skills"] {
            let path = runtime.join(root).join(name).join("SKILL.md");
            if path.is_file() {
                candidates.push(path);
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut skills = BTreeMap::new();
    for (index, path) in candidates.into_iter().enumerate() {
        if !seen.insert(path.canonicalize()?) {
            continue;
        }
        let text = read_text(&path, 32 * 1024)?;
        let (declared_name, description) = metadata(&text);
        let name = declared_name
            .or_else(|| path.parent()?.file_name()?.to_str().map(str::to_owned))
            .filter(|name| {
                !name.is_empty()
                    && name.len() <= 128
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            })
            .unwrap_or_else(|| format!("extra-{index}"));
        // First wins: explicit --skill overrides bundled entries, package layout
        // wins over the source-layout fallback. Never send duplicate bodies.
        skills
            .entry(format!("skills/{name}/SKILL.md"))
            .or_insert(Skill { path, description });
    }
    ensure!(skills.len() <= 64, "at most 64 reference skills");
    Ok(skills)
}

fn metadata(text: &str) -> (Option<String>, String) {
    let mut lines = text.lines();
    if lines.next() != Some("---") {
        return (None, "Reference skill; load only when relevant.".into());
    }
    let mut name = None;
    let mut description = String::new();
    let mut continuation = false;
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        if let Some(value) = line.strip_prefix("name:") {
            name = Some(value.trim().trim_matches(['\'', '"']).to_owned());
            continuation = false;
        } else if let Some(value) = line.strip_prefix("description:") {
            let value = value.trim().trim_matches(['\'', '"']);
            if !matches!(value, ">" | "|" | ">-" | "|-") {
                description.push_str(value);
            }
            continuation = true;
        } else if continuation && line.starts_with([' ', '\t']) {
            description.push(' ');
            description.push_str(line.trim());
        } else {
            continuation = false;
        }
    }
    if description.is_empty() {
        description = "Reference skill; load only when relevant.".into();
    }
    (name, description.chars().take(768).collect())
}

pub fn summary(skills: &BTreeMap<String, Skill>) -> Value {
    Value::Array(
        skills
            .iter()
            .map(|(path, skill)| {
                json!({
                    "path":path, "description":skill.description,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn catalog_has_descriptions_not_bodies_and_deduplicates_layouts() {
        let dir = tempfile::tempdir().unwrap();
        for root in ["skills", "agent-skills/skills"] {
            let path = dir.path().join(root).join("rime-schema");
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("SKILL.md"), "---\nname: rime-schema\ndescription: >\n  Schema help\n  when editing.\n---\nBODY-NOT-IN-CATALOG").unwrap();
        }
        let extra = dir.path().join("skills/rime-schema/SKILL.md");
        let skills = catalog(dir.path(), &[extra]).unwrap();
        assert_eq!(skills.len(), 1);
        let summary = summary(&skills).to_string();
        assert!(summary.contains("Schema help when editing."));
        assert!(!summary.contains("BODY-NOT-IN-CATALOG"));
        assert!(skills.contains_key("skills/rime-schema/SKILL.md"));
        let (name, description) = metadata("No frontmatter\nSECRET-BODY");
        assert!(name.is_none());
        assert!(!description.contains("SECRET-BODY"));
    }
}
