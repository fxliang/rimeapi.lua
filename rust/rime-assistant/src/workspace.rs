use anyhow::{bail, ensure, Context, Result};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};
use walkdir::WalkDir;

pub type Inventory = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub source_user: PathBuf,
    pub source_shared: PathBuf,
    pub baseline: Inventory,
}

pub struct Workspace {
    pub root: PathBuf,
    pub manifest: Manifest,
    _lock: fs::File,
}

pub struct WritebackPreview {
    pub text: String,
    live_revision: String,
    draft_revision: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WritebackRegistry {
    source_user: PathBuf,
    managed: BTreeSet<String>,
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // Explicit unlock also releases a flock temporarily inherited by a
        // concurrently spawning Unix child before its close-on-exec takes effect.
        let _ = FileExt::unlock(&self._lock);
    }
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn relative(path: &str) -> Result<&Path> {
    ensure!(
        !path.is_empty() && !path.contains(['\\', ':', '\0']),
        "invalid relative path: {path}"
    );
    ensure!(
        path.split('/')
            .all(|p| !p.is_empty() && p != "." && p != ".."),
        "invalid relative path: {path}"
    );
    for name in path.split('/') {
        ensure!(
            !name
                .chars()
                .any(|c| c.is_control() || "<>\"|?*".contains(c))
                && !name.ends_with(['.', ' ']),
            "non-portable filename: {path}"
        );
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && matches!(stem.as_bytes()[3], b'1'..=b'9'));
        ensure!(!device, "reserved device filename: {path}");
    }
    let p = Path::new(path);
    ensure!(
        p.components().all(|c| matches!(c, Component::Normal(_))),
        "unsafe path: {path}"
    );
    Ok(p)
}

fn excluded(path: &Path) -> bool {
    path.components().any(|c| {
        let n = c.as_os_str().to_string_lossy();
        matches!(n.as_ref(), "build" | ".git" | "log" | "logs")
            || n.ends_with(".userdb")
            || n.ends_with(".userdb.txt")
            || n.ends_with(".log")
    })
}

/// Reject links instead of silently following them into live data or omitting dependencies.
pub fn files(root: &Path) -> Result<Vec<PathBuf>> {
    files_filtered(root, false)
}

fn files_filtered(root: &Path, filter: bool) -> Result<Vec<PathBuf>> {
    ensure!(
        fs::symlink_metadata(root)?.is_dir(),
        "not a regular directory: {}",
        crate::ui::display_path(root)
    );
    let mut out = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_entry(|entry| {
            !filter || !excluded(entry.path().strip_prefix(root).unwrap_or(Path::new("")))
        })
    {
        let e = entry?;
        ensure!(
            !e.file_type().is_symlink(),
            "symbolic links are not supported: {}",
            crate::ui::display_path(e.path())
        );
        ensure!(
            e.file_type().is_dir() || e.file_type().is_file(),
            "special file: {}",
            crate::ui::display_path(e.path())
        );
        if e.file_type().is_file() {
            out.push(e.path().strip_prefix(root)?.to_path_buf());
            ensure!(out.len() <= 50_000, "too many files");
        }
    }
    out.sort();
    Ok(out)
}

pub fn copy_tree(src: &Path, dst: &Path, filter: bool) -> Result<()> {
    let paths = files_filtered(src, filter)?;
    let mut total = 0u64;
    for p in paths {
        if filter && excluded(&p) {
            continue;
        }
        let size = fs::metadata(src.join(&p))?.len();
        total += size;
        ensure!(
            size <= 512 * 1024 * 1024 && total <= 2 * 1024 * 1024 * 1024,
            "snapshot exceeds size budget"
        );
        let target = dst.join(&p);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(src.join(&p), target)?;
    }
    fs::create_dir_all(dst)?;
    Ok(())
}

pub fn inventory(root: &Path) -> Result<Inventory> {
    files(root)?
        .into_iter()
        .map(|p| {
            let name = p.to_str().context("non UTF-8 filename")?.replace('\\', "/");
            relative(&name)?;
            Ok((name, hash(&fs::read(root.join(p))?)))
        })
        .collect()
}

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

impl Workspace {
    pub fn init(root: &Path, user: &Path, shared: &Path) -> Result<Self> {
        let user = user.canonicalize().context("user data directory")?;
        let shared = shared.canonicalize().context("shared data directory")?;
        let name = root
            .file_name()
            .context("workspace needs a directory name")?;
        let parent = root
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let root = parent.canonicalize()?.join(name);
        for src in [&user, &shared] {
            ensure!(
                !root.starts_with(src) && !src.starts_with(&root),
                "workspace and source must not overlap"
            );
        }
        fs::create_dir(&root)
            .context("workspace must not already exist (use an existing parent)")?;
        // Failed initialization is deliberately left available for inspection, never recursively deleted.
        for (name, source) in [("user", &user), ("shared", &shared)] {
            copy_tree(source, &root.join("baseline").join(name), true)?;
            copy_tree(
                &root.join("baseline").join(name),
                &root.join("work").join(name),
                false,
            )?;
        }
        let baseline = inventory(&root.join("baseline"))?;
        let manifest = Manifest {
            format: 1,
            source_user: user,
            source_shared: shared,
            baseline,
        };
        write_json(&root.join("workspace.json"), &manifest)?;
        fs::write(root.join("WORKSPACE.md"), "# Rime assistant workspace\n\nRead the bundled skills/rime-assistant/SKILL.md. Edit work/user only; work/shared is a copied fallback. Define suite.json with non-empty typed cases, then run rime-assistant test. baseline is immutable. Never run schema_tester on live sources. This is file isolation, NOT an OS security sandbox.\n")?;
        Self::open(&root)
    }

    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        files(&root)?; // Includes metadata files and all parents: no link-based escapes.
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(".lock"))?;
        lock.try_lock_exclusive()
            .context("workspace is already in use")?;
        let manifest: Manifest = serde_json::from_slice(&fs::read(root.join("workspace.json"))?)?;
        ensure!(manifest.format == 1, "unsupported workspace version");
        ensure!(
            inventory(&root.join("baseline"))? == manifest.baseline,
            "baseline snapshot was modified"
        );
        let ws = Self {
            root,
            manifest,
            _lock: lock,
        };
        ws.verify()?;
        Ok(ws)
    }

    pub fn verify(&self) -> Result<()> {
        files(&self.root)?;
        ensure!(
            inventory(&self.root.join("baseline"))? == self.manifest.baseline,
            "baseline snapshot was modified"
        );
        ensure!(
            inventory(&self.root.join("work/shared"))?
                == inventory(&self.root.join("baseline/shared"))?,
            "work/shared is read-only; change user overrides instead"
        );
        Ok(())
    }

    pub fn revision(&self) -> Result<String> {
        self.verify()?;
        Ok(hash(&serde_json::to_vec(&inventory(
            &self.root.join("work"),
        )?)?))
    }

    /// Clear the conversation and its rewind/test caches, never configuration or
    /// acceptance state. Only these explicit workspace-local targets are removed.
    pub fn clear_history(&self) -> Result<()> {
        self.verify()?;
        let mut caches = Vec::new();
        for name in ["runs", "checkpoints"] {
            let path = self.root.join(name);
            match fs::symlink_metadata(&path) {
                Ok(meta) => {
                    ensure!(
                        meta.is_dir() && !meta.file_type().is_symlink(),
                        "{name} must be a regular directory"
                    );
                    caches.push(path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        let conversation = self.root.join("conversation.json");
        match fs::symlink_metadata(&conversation) {
            Ok(meta) => ensure!(
                meta.is_file() && !meta.file_type().is_symlink(),
                "conversation.json must be a regular file"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        for path in caches {
            fs::remove_dir_all(&path).with_context(|| {
                format!(
                    "clear {}; cleanup may be incomplete",
                    crate::ui::display_path(&path)
                )
            })?;
        }
        write_json(&conversation, &Vec::<serde_json::Value>::new())?;
        Ok(())
    }

    /// Only disposable deployment copies; drafts, snapshots and reports survive.
    pub fn clear_cache(&self) -> Result<String> {
        self.verify()?;
        let runs = self.root.join("runs");
        match fs::symlink_metadata(&runs) {
            Ok(meta) => {
                ensure!(
                    meta.is_dir() && !meta.file_type().is_symlink(),
                    "cache must be a regular directory"
                );
                fs::remove_dir_all(&runs).context("clear test run cache")?;
                Ok("Test cache cleared (runs/). Draft, snapshot, proposal, suite and reports kept.".into())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok("No test cache to clear.".into())
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn diff(&self) -> Result<String> {
        self.verify()?;
        let current = inventory(&self.root.join("work"))?;
        let mut names: Vec<_> = self
            .manifest
            .baseline
            .keys()
            .chain(current.keys())
            .collect();
        names.sort();
        names.dedup();
        let mut out = String::new();
        for name in names {
            if current.get(name) == self.manifest.baseline.get(name) {
                continue;
            }
            let old = fs::read(self.root.join("baseline").join(name)).unwrap_or_default();
            let new = fs::read(self.root.join("work").join(name)).unwrap_or_default();
            match (std::str::from_utf8(&old), std::str::from_utf8(&new)) {
                (Ok(a), Ok(b)) => out.push_str(
                    &similar::TextDiff::from_lines(a, b)
                        .unified_diff()
                        .header(&format!("a/{name}"), &format!("b/{name}"))
                        .to_string(),
                ),
                _ => out.push_str(&format!("Binary file changed: {name}\n")),
            }
        }
        Ok(out)
    }

    pub fn export(&self, target: &Path) -> Result<()> {
        crate::testing::require_pass(self)?;
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()?;
        let dest = parent.join(
            target
                .file_name()
                .context("export needs a directory name")?,
        );
        for src in [
            &self.root,
            &self.manifest.source_user,
            &self.manifest.source_shared,
        ] {
            ensure!(
                !dest.starts_with(src) && !src.starts_with(&dest),
                "export and workspace/sources must not overlap"
            );
        }
        fs::create_dir(&dest).context("export directory must not exist")?;
        for dir in ["baseline", "work", "reports"] {
            if self.root.join(dir).exists() {
                copy_tree(&self.root.join(dir), &dest.join(dir), false)?;
            }
        }
        for name in [
            "workspace.json",
            "WORKSPACE.md",
            "suite.json",
            "proposal.json",
        ] {
            if self.root.join(name).exists() {
                fs::copy(self.root.join(name), dest.join(name))?;
            }
        }
        fs::write(dest.join("changes.diff"), self.diff()?)?;
        Ok(())
    }

    fn live_user_root(&self) -> Result<PathBuf> {
        ensure!(
            fs::symlink_metadata(&self.manifest.source_user)?.is_dir(),
            "live user root is not a regular directory"
        );
        let source = self
            .manifest
            .source_user
            .canonicalize()
            .context("live user directory")?;
        ensure!(
            !source.starts_with(&self.root) && !self.root.starts_with(&source),
            "live user directory overlaps workspace"
        );
        Ok(source)
    }

    fn managed_user_paths(&self, current: &Inventory) -> Result<BTreeSet<String>> {
        let mut names: BTreeSet<_> = self
            .manifest
            .baseline
            .keys()
            .filter_map(|name| name.strip_prefix("user/").map(str::to_owned))
            .chain(current.keys().cloned())
            .collect();
        let path = self.root.join("writeback.json");
        if path.exists() {
            let registry: WritebackRegistry =
                serde_json::from_str(&read_text(&path, 8 * 1024 * 1024)?)?;
            ensure!(
                registry.source_user == self.manifest.source_user,
                "write-back target changed; inspect writeback.json"
            );
            names.extend(registry.managed);
        }
        for name in &names {
            relative(name)?;
            ensure!(
                !excluded(Path::new(name)),
                "generated/private live path cannot be managed: {name}"
            );
        }
        Ok(names)
    }

    fn safe_live_path(source: &Path, name: &str) -> Result<PathBuf> {
        let mut path = source.to_path_buf();
        let parts: Vec<_> = relative(name)?.components().collect();
        for (i, part) in parts.iter().enumerate() {
            path.push(part.as_os_str());
            match fs::symlink_metadata(&path) {
                Ok(meta) => {
                    ensure!(
                        !meta.file_type().is_symlink(),
                        "live symbolic link is not supported: {name}"
                    );
                    ensure!(
                        if i + 1 == parts.len() {
                            meta.is_file()
                        } else {
                            meta.is_dir()
                        },
                        "live path type conflicts: {name}"
                    );
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        Ok(path)
    }

    fn live_inventory(&self, names: &BTreeSet<String>) -> Result<(PathBuf, Inventory)> {
        let source = self.live_user_root()?;
        let mut live = Inventory::new();
        for name in names {
            let path = Self::safe_live_path(&source, name)?;
            if path.exists() {
                live.insert(name.clone(), hash(&fs::read(path)?));
            }
        }
        Ok((source, live))
    }

    fn live_revision(source: &Path, names: &BTreeSet<String>, live: &Inventory) -> Result<String> {
        Ok(hash(&serde_json::to_vec(&(source, names, live))?))
    }

    /// Model-visible status is distinct from baseline-to-draft diff. Untracked live
    /// files, databases, build outputs and logs are neither read nor synchronized.
    pub fn live_status(&self) -> Result<String> {
        self.verify()?;
        let current = inventory(&self.root.join("work/user"))?;
        let names = self.managed_user_paths(&current)?;
        let (_, live) = self.live_inventory(&names)?;
        let changed: Vec<_> = names
            .iter()
            .filter(|name| current.get(*name) != live.get(*name))
            .collect();
        let mut text = format!("{} tracked user files differ between LIVE user and COPY. A zero baseline diff does NOT mean live matches.\n", changed.len());
        for name in changed.iter().take(100) {
            if text.len() + name.len() + 100 > 16 * 1024 {
                text.push_str("[Live status truncated.]\n");
                break;
            }
            text.push_str(&format!(
                "user/{name}: live={}, copy={}\n",
                if live.contains_key(*name) {
                    "present"
                } else {
                    "absent"
                },
                if current.contains_key(*name) {
                    "present"
                } else {
                    "absent"
                }
            ));
        }
        if changed.len() > 100 {
            text.push_str("[Only the first 100 differing paths are listed.]\n");
        }
        Ok(text)
    }

    pub fn read_live_user(&self, name: &str, max: u64) -> Result<String> {
        self.verify()?;
        let current = inventory(&self.root.join("work/user"))?;
        ensure!(
            self.managed_user_paths(&current)?.contains(name),
            "live read is limited to tracked user paths"
        );
        read_text(&Self::safe_live_path(&self.live_user_root()?, name)?, max)
    }

    // A rewind to an exact import snapshot may predate the first suite. Restoring
    // that snapshot is not acceptance: authorize only this unchanged, suite-less
    // restored revision, and still require the normal live/draft preview consent.
    fn is_snapshot_restoration(&self) -> Result<bool> {
        self.verify()?;
        if self.root.join("suite.json").exists() || !self.root.join("last-restore.json").exists() {
            return Ok(false);
        }
        let restored: serde_json::Value =
            serde_json::from_str(&read_text(&self.root.join("last-restore.json"), 16 * 1024)?)?;
        let matches_restore = match restored.get("revision").and_then(|v| v.as_str()) {
            Some(revision) => revision == self.revision()?,
            None => {
                // Older releases did not record the restored revision. Validate
                // their content-addressed checkpoint instead (never trust a path).
                let id = restored
                    .get("checkpoint")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Ok(false);
                }
                let bytes = fs::read(self.root.join("checkpoints").join(id).join("snapshot.json"))?;
                ensure!(hash(&bytes) == id, "checkpoint metadata was modified");
                let snapshot: serde_json::Value = serde_json::from_slice(&bytes)?;
                snapshot.get("user")
                    == Some(&serde_json::to_value(inventory(
                        &self.root.join("baseline/user"),
                    )?)?)
                    && snapshot.get("metadata").and_then(|v| v.get("suite.json"))
                        == Some(&serde_json::Value::Null)
            }
        };
        Ok(matches_restore && inventory(&self.root.join("work"))? == self.manifest.baseline)
    }

    fn require_writeback(&self) -> Result<bool> {
        if self.is_snapshot_restoration()? {
            return Ok(true);
        }
        crate::testing::require_pass(self)?;
        Ok(false)
    }

    /// Preview the actual live-to-draft transition, including reverting a prior
    /// write-back to baseline. Bind consent to BOTH states, never an old proposal.
    pub fn preview_apply_to_user(&self) -> Result<WritebackPreview> {
        let restoring = self.require_writeback()?;
        let current = inventory(&self.root.join("work/user"))?;
        let names = self.managed_user_paths(&current)?;
        let (source, live) = self.live_inventory(&names)?;
        let changed: Vec<_> = names
            .iter()
            .filter(|name| current.get(*name) != live.get(*name))
            .collect();
        ensure!(
            !changed.is_empty(),
            "Tracked live user files already match the COPY; nothing was written."
        );
        let mut text = crate::ui_format!(
            "Write-back preview (NOT written yet).\nLIVE user target: {}\nSource: {}\n{} tracked files will change: LIVE -> COPY, not import baseline -> COPY.\nThis replaces live contents of the listed files, including any live-only edits. Review before confirming.\nShared/untracked files are NOT changed. Enter write back, Esc cancel.\n\n",
            "写回预览（尚未写入）。\n真实用户目录：{}\n来源：{}\n将修改 {} 个已跟踪文件：真实目录 -> 副本，而非导入基线 -> 副本。\n这会替换所列真实文件的内容，包括仅在真实目录中的修改。请审阅后确认。\n不会修改共享目录或未跟踪文件。Enter 写回，Esc 取消。\n\n",
            "寫回預覽（尚未寫入）。\n實際使用者目錄：{}\n來源：{}\n將修改 {} 個已追蹤檔案：實際目錄 -> 副本，而非匯入基準 -> 副本。\n這會取代所列實際檔案的內容，包括僅在實際目錄中的修改。請檢閱後確認。\n不會修改共用目錄或未追蹤檔案。Enter 寫回，Esc 取消。\n\n",
            crate::ui::display_path(&source), crate::ui::display_path(&self.root.join("work/user")), changed.len()
        );
        if restoring {
            text.insert_str(0, crate::i18n::text("IMPORT SNAPSHOT RESTORATION — NOT acceptance-tested. Rewind restored the exact imported configuration without suite.json. This explicitly restores tracked LIVE files to that snapshot; it does not certify input-method behavior.\n\n"));
        }
        for name in &changed {
            let old = if live.contains_key(*name) {
                self.read_live_user(name, 32 * 1024).ok()
            } else {
                Some(String::new())
            };
            let new = if current.contains_key(*name) {
                read_text(&self.root.join("work/user").join(name), 32 * 1024).ok()
            } else {
                Some(String::new())
            };
            let diff = match (old, new) {
                (Some(old), Some(new)) => similar::TextDiff::from_lines(&old, &new)
                    .unified_diff()
                    .header(&format!("live/user/{name}"), &format!("copy/user/{name}"))
                    .to_string(),
                _ => format!("{name}: binary/oversized change; textual preview unavailable\n"),
            };
            ensure!(
                text.len() + diff.len() <= 128 * 1024,
                "write-back preview exceeds 128 KiB; narrow the changes before approving"
            );
            text.push_str(&diff);
        }
        // Abort if any tracked live content changed while its preview was built.
        ensure!(
            self.live_inventory(&names)?.1 == live,
            "live files changed during preview; review again"
        );
        Ok(WritebackPreview {
            text,
            live_revision: Self::live_revision(&source, &names, &live)?,
            draft_revision: self.revision()?,
        })
    }

    /// Only called after explicit consent to the exact live/draft preview above.
    pub fn apply_to_user(&self, preview: &WritebackPreview) -> Result<String> {
        self.require_writeback()?;
        ensure!(
            self.revision()? == preview.draft_revision,
            "COPY changed since write-back preview; review again"
        );
        let current = inventory(&self.root.join("work/user"))?;
        let names = self.managed_user_paths(&current)?;
        let (source, live) = self.live_inventory(&names)?;
        ensure!(
            Self::live_revision(&source, &names, &live)? == preview.live_revision,
            "LIVE user files changed since preview; nothing was written. Review again"
        );
        // Register paths before I/O so a partial write or later rewind cannot
        // orphan newly added files that must subsequently be removed from live.
        write_json(
            &self.root.join("writeback.json"),
            &WritebackRegistry {
                source_user: self.manifest.source_user.clone(),
                managed: names.clone(),
            },
        )?;
        let mut changed = 0usize;
        for name in &names {
            let old = live.get(name);
            let new = current.get(name);
            if old == new {
                continue;
            }
            let target = Self::safe_live_path(&source, name)?;
            if new.is_none() {
                if target.exists() {
                    fs::remove_file(&target).with_context(|| {
                        format!("remove live user file {}", crate::ui::display_path(&target))
                    })?;
                }
            } else {
                let source_file = self.root.join("work/user").join(name);
                fs::create_dir_all(target.parent().context("live user parent")?)?;
                fs::copy(source_file, &target).with_context(|| {
                    format!("write live user file {}", crate::ui::display_path(&target))
                })?;
            }
            changed += 1;
        }
        ensure!(
            self.live_inventory(&names)?.1 == current,
            "live write-back did not match the accepted copy; inspect files before retrying"
        );
        Ok(crate::ui_format!(
            "Applied {changed} changed file(s) to live user directory: {}",
            "已将 {changed} 个文件的修改写入真实用户目录：{}",
            "已將 {changed} 個檔案的修改寫入實際使用者目錄：{}",
            crate::ui::display_path(&source)
        ))
    }
}

pub fn read_text(path: &Path, max: u64) -> Result<String> {
    if fs::metadata(path)?.len() > max {
        bail!(
            "text file exceeds {max} byte budget: {}",
            crate::ui::display_path(path)
        );
    }
    Ok(fs::read_to_string(path)?)
}
