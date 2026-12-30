use crate::{
    testing::Suite,
    workspace::{hash, read_text, relative, write_json, Workspace},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub path: String,
    pub expected_sha256: Option<String>,
    pub content: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub revision: String,
    pub summary: String,
    pub edits: Vec<Edit>,
    pub suite: Suite,
}

impl Proposal {
    pub fn validate(&self, ws: &Workspace) -> Result<()> {
        ensure!(
            self.revision == ws.revision()?,
            "stale proposal; workspace changed, generate a new proposal"
        );
        self.suite.validate()?;
        ensure!(
            self.edits.len() <= 32 && !self.summary.trim().is_empty(),
            "invalid proposal"
        );
        let mut seen = BTreeSet::new();
        for edit in &self.edits {
            let p = relative(&edit.path)?;
            ensure!(
                edit.path.starts_with("user/") && p.components().count() > 1,
                "only user/ files are writable"
            );
            ensure!(seen.insert(&edit.path), "duplicate edit");
            ensure!(edit.content.len() <= 256 * 1024, "edit too large");
            ensure!(
                !p.components()
                    .any(|c| matches!(c.as_os_str().to_str(), Some("build" | ".git"))
                        || c.as_os_str().to_string_lossy().ends_with(".userdb")),
                "cannot edit generated/private data"
            );
            let path = ws.root.join("work").join(p);
            if path.exists() {
                ensure!(
                    edit.expected_sha256.as_deref()
                        == Some(&hash(read_text(&path, 256 * 1024)?.as_bytes())),
                    "file changed: {}",
                    edit.path
                );
            } else {
                ensure!(
                    edit.expected_sha256.is_none(),
                    "new file must have null expected_sha256"
                );
            }
            let mut parent = path.parent();
            while let Some(p) = parent {
                if p == ws.root {
                    break;
                }
                ensure!(!p.exists() || p.is_dir(), "parent is not a directory");
                parent = p.parent();
            }
        }
        Ok(())
    }

    pub fn load(ws: &Workspace) -> Result<Self> {
        serde_json::from_str(&read_text(&ws.root.join("proposal.json"), 2 * 1024 * 1024)?)
            .context("invalid proposal.json")
    }

    pub fn preview(&self, ws: &Workspace) -> Result<String> {
        self.validate(ws)?;
        let mut out = format!("{}\n\n", self.summary);
        for edit in &self.edits {
            let old = fs::read_to_string(ws.root.join("work").join(&edit.path)).unwrap_or_default();
            out.push_str(
                &similar::TextDiff::from_lines(&old, &edit.content)
                    .unified_diff()
                    .header(&edit.path, &edit.path)
                    .to_string(),
            );
        }
        out.push_str(&format!(
            "\nAcceptance suite:\n```json\n{}\n```",
            serde_json::to_string_pretty(&self.suite)?
        ));
        Ok(out)
    }

    pub fn apply(&self, ws: &Workspace) -> Result<()> {
        self.validate(ws)?;
        // All edits are checked before writing. A failed I/O operation is not reported as success;
        // the stale revision then prevents accidentally reapplying a partially written proposal.
        for edit in &self.edits {
            let path = ws.root.join("work").join(&edit.path);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, &edit.content)?;
        }
        write_json(&ws.root.join("suite.json"), &self.suite)?;
        Ok(())
    }
}
