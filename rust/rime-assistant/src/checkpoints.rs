//! Content-addressed draft checkpoints. Live input-method directories are never touched.
use crate::workspace::{hash, inventory, read_text, relative, write_json, Inventory, Workspace};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs};

#[derive(Serialize, Deserialize)]
struct Snapshot {
    user: Inventory,
    metadata: BTreeMap<String, Option<String>>,
}

fn valid_id(id: &str) -> Result<()> {
    ensure!(
        id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid checkpoint ID"
    );
    Ok(())
}

pub fn capture(ws: &Workspace) -> Result<String> {
    ws.verify()?;
    let user = inventory(&ws.root.join("work/user"))?;
    let mut metadata = BTreeMap::new();
    for name in ["suite.json", "proposal.json", "request.txt"] {
        let path = ws.root.join(name);
        metadata.insert(
            name.to_string(),
            if path.exists() {
                Some(read_text(&path, 2 * 1024 * 1024)?)
            } else {
                None
            },
        );
    }
    let snapshot = Snapshot { user, metadata };
    let bytes = serde_json::to_vec(&snapshot)?;
    let id = hash(&bytes);
    let root = ws.root.join("checkpoints").join(&id);
    if !root.join("snapshot.json").exists() {
        fs::create_dir_all(root.join("user"))?;
        for (name, expected) in &snapshot.user {
            if ws.manifest.baseline.get(&format!("user/{name}")) != Some(expected) {
                let dest = root.join("user").join(relative(name)?);
                fs::create_dir_all(dest.parent().context("checkpoint parent")?)?;
                fs::copy(ws.root.join("work/user").join(name), dest)?;
            }
        }
        fs::write(root.join("snapshot.json"), bytes)?;
    }
    Ok(id)
}

pub fn restore(ws: &Workspace, id: &str) -> Result<()> {
    valid_id(id)?;
    ws.verify()?;
    let root = ws.root.join("checkpoints").join(id);
    let bytes = fs::read(root.join("snapshot.json")).context("checkpoint unavailable")?;
    ensure!(hash(&bytes) == id, "checkpoint metadata was modified");
    let snapshot: Snapshot = serde_json::from_slice(&bytes)?;
    let baseline = inventory(&ws.root.join("baseline/user"))?;
    // Validate all stored contents and paths before touching the draft.
    for (name, expected) in &snapshot.user {
        relative(name)?;
        let source = if baseline.get(name) == Some(expected) {
            ws.root.join("baseline/user").join(name)
        } else {
            root.join("user").join(name)
        };
        ensure!(
            hash(&fs::read(source)?) == *expected,
            "checkpoint content changed: {name}"
        );
    }
    for name in snapshot.metadata.keys() {
        ensure!(
            matches!(
                name.as_str(),
                "suite.json" | "proposal.json" | "request.txt"
            ),
            "invalid checkpoint metadata"
        );
    }
    // Save the current draft before preparing or replacing any copied files.
    capture(ws)?;
    // Keep a complete temporary draft before switching it, so partial preparation
    // never destroys current edits. Its sibling is retained on an I/O failure.
    let staging = ws.root.join(format!("restore-{id}"));
    ensure!(
        !staging.exists(),
        "previous restore staging exists; inspect it before retrying"
    );
    fs::create_dir(&staging)?;
    for (name, expected) in &snapshot.user {
        let source = if baseline.get(name) == Some(expected) {
            ws.root.join("baseline/user").join(name)
        } else {
            root.join("user").join(name)
        };
        let dest = staging.join(name);
        fs::create_dir_all(dest.parent().context("restore parent")?)?;
        fs::copy(source, dest)?;
    }
    ensure!(
        inventory(&staging)? == snapshot.user,
        "checkpoint changed while preparing restore; draft was not replaced"
    );
    // Invalidate acceptance before changing any files, including partial failures.
    let latest = ws.root.join("reports/latest.json");
    if latest.exists() {
        fs::remove_file(latest)?;
    }
    let current = ws.root.join("work/user");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let backup = ws.root.join(format!("restore-backup-{stamp}"));
    ensure!(!backup.exists(), "restore backup already exists");
    fs::rename(&current, &backup)?;
    if let Err(error) = fs::rename(&staging, &current) {
        fs::rename(&backup, &current)
            .context("restore failed; old draft remains in restore-backup directory")?;
        return Err(error.into());
    }
    for name in ["suite.json", "proposal.json", "request.txt"] {
        match snapshot.metadata.get(name).and_then(Option::as_ref) {
            Some(text) => fs::write(ws.root.join(name), text)?,
            None if ws.root.join(name).exists() => fs::remove_file(ws.root.join(name))?,
            None => {}
        }
    }
    // A rollback never reuses acceptance, even if it matches an earlier revision.
    // Only discard this operation's temporary full-tree backup after success;
    // the compact pre-restore checkpoint above retains the previous draft.
    fs::remove_dir_all(&backup)?;
    write_json(
        &ws.root.join("last-restore.json"),
        &serde_json::json!({"checkpoint": id, "live_files_unchanged": true, "revision": ws.revision()?}),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        for name in ["user", "shared"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        fs::write(dir.path().join("user/test.yaml"), "original: true\n").unwrap();
        fs::write(dir.path().join("user/deleted.yaml"), "keep: true\n").unwrap();
        let ws = Workspace::init(
            &dir.path().join("workspace"),
            &dir.path().join("user"),
            &dir.path().join("shared"),
        )
        .unwrap();
        (dir, ws)
    }

    #[test]
    fn checkpoint_restores_draft_and_metadata_not_live_files_and_invalidates_acceptance() {
        let (dir, ws) = fixture();
        fs::write(ws.root.join("suite.json"), "old suite").unwrap();
        let first = capture(&ws).unwrap();
        assert_eq!(capture(&ws).unwrap(), first, "identical states deduplicate");
        assert!(
            inventory(&ws.root.join("checkpoints").join(&first).join("user"))
                .unwrap()
                .is_empty(),
            "unchanged baseline files need no extra copy"
        );
        fs::write(ws.root.join("work/user/test.yaml"), "modified: true\n").unwrap();
        fs::remove_file(ws.root.join("work/user/deleted.yaml")).unwrap();
        fs::write(ws.root.join("work/user/added.yaml"), "added: true\n").unwrap();
        fs::write(ws.root.join("suite.json"), "new suite").unwrap();
        fs::write(ws.root.join("proposal.json"), "new proposal").unwrap();
        let second = capture(&ws).unwrap();
        assert_ne!(first, second);
        fs::create_dir(ws.root.join("reports")).unwrap();
        fs::write(ws.root.join("reports/latest.json"), "old acceptance").unwrap();
        fs::write(
            dir.path().join("user/test.yaml"),
            "already written to live\n",
        )
        .unwrap();
        let root = ws.root.clone();
        drop(ws);
        let ws = Workspace::open(&root).unwrap();
        restore(&ws, &first).unwrap();
        assert_eq!(
            fs::read_to_string(ws.root.join("work/user/test.yaml")).unwrap(),
            "original: true\n"
        );
        assert!(ws.root.join("work/user/deleted.yaml").exists());
        assert!(!ws.root.join("work/user/added.yaml").exists());
        assert_eq!(
            fs::read_to_string(ws.root.join("suite.json")).unwrap(),
            "old suite"
        );
        assert!(!ws.root.join("proposal.json").exists());
        assert!(!ws.root.join("reports/latest.json").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("user/test.yaml")).unwrap(),
            "already written to live\n"
        );
        restore(&ws, &second).unwrap();
        assert_eq!(
            fs::read_to_string(ws.root.join("work/user/test.yaml")).unwrap(),
            "modified: true\n"
        );
        assert!(ws.root.join("work/user/added.yaml").exists());
        assert!(!ws.root.join("work/user/deleted.yaml").exists());
        assert_eq!(
            fs::read_to_string(ws.root.join("proposal.json")).unwrap(),
            "new proposal"
        );
        ws.verify().unwrap();
    }

    #[test]
    fn invalid_or_corrupt_checkpoints_never_touch_the_draft() {
        let (_dir, ws) = fixture();
        fs::write(ws.root.join("work/user/test.yaml"), "modified").unwrap();
        let id = capture(&ws).unwrap();
        let before = ws.revision().unwrap();
        for bad in ["../escape", "", &"f".repeat(64)] {
            assert!(restore(&ws, bad).is_err());
        }
        fs::write(
            ws.root.join("checkpoints").join(&id).join("user/test.yaml"),
            "tampered",
        )
        .unwrap();
        assert!(restore(&ws, &id).is_err());
        assert_eq!(ws.revision().unwrap(), before);
    }

    #[test]
    fn file_directory_shape_changes_can_be_rewound() {
        let (_dir, ws) = fixture();
        let id = capture(&ws).unwrap();
        fs::remove_file(ws.root.join("work/user/test.yaml")).unwrap();
        fs::create_dir(ws.root.join("work/user/test.yaml")).unwrap();
        fs::write(ws.root.join("work/user/test.yaml/nested"), "temporary").unwrap();
        restore(&ws, &id).unwrap();
        assert!(ws.root.join("work/user/test.yaml").is_file());
        assert_eq!(
            fs::read_to_string(ws.root.join("work/user/test.yaml")).unwrap(),
            "original: true\n"
        );
    }
}
