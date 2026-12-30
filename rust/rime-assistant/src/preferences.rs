use crate::{
    ai::{self, AiOptions},
    workspace::read_text,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub language: crate::i18n::Language,
    pub last_workspace: Option<PathBuf>,
    pub user_source: Option<PathBuf>,
    pub shared_source: Option<PathBuf>,
    pub runtime: Option<PathBuf>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub user_agent: Option<String>,
    pub api: Option<ai::Api>,
    /// Local credential. This file is user-private configuration, never copied to a workspace.
    pub api_key: Option<String>,
    pub providers: Vec<Provider>,
    pub selected_provider: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub name: String,
    pub base_url: String,
    pub api_key_env: String,
    pub models: Vec<String>,
    pub selected_model: Option<String>,
    /// Local credential for this provider; never copied to a workspace.
    #[serde(default)]
    pub api_key: Option<String>,
}

impl Provider {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.name.trim().is_empty() && self.name.len() <= 128,
            "Provider name needs 1..128 bytes"
        );
        ai::endpoint(&self.base_url)?;
        ensure!(
            !self.api_key_env.is_empty()
                && self
                    .api_key_env
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "Invalid key environment variable name"
        );
        ensure!(
            !self.models.is_empty() && self.models.len() <= 64,
            "Add 1..64 model IDs"
        );
        let mut unique = std::collections::BTreeSet::new();
        for model in &self.models {
            ensure!(
                !model.trim().is_empty()
                    && model.len() <= 256
                    && !model.chars().any(char::is_control)
                    && unique.insert(model),
                "Empty, duplicate or invalid model ID"
            );
        }
        ensure!(
            self.selected_model
                .as_ref()
                .is_none_or(|m| self.models.contains(m)),
            "Selected model is not in provider"
        );
        Ok(())
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

pub fn app_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".rime-assistant"))
}

pub fn workspaces_dir() -> Result<PathBuf> {
    Ok(app_dir()
        .context("Cannot find user home directory")?
        .join("workspaces"))
}

pub fn config_path() -> Option<PathBuf> {
    app_dir().map(|directory| directory.join("settings.json"))
}

fn legacy_config_path() -> Option<PathBuf> {
    let directory = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if let Some(path) = std::env::var_os("XDG_CONFIG_HOME").filter(|p| !p.is_empty()) {
        Some(PathBuf::from(path))
    } else {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home).join(if cfg!(target_os = "macos") {
                "Library/Application Support"
            } else {
                ".config"
            })
        })
    }?;
    Some(directory.join("rime-assistant/settings.json"))
}

impl Preferences {
    pub fn set_current(
        &mut self,
        base_url: Option<String>,
        model: Option<String>,
        api_key: Option<String>,
    ) {
        if let Some(provider) = self
            .providers
            .iter_mut()
            .find(|p| Some(&p.name) == self.selected_provider.as_ref())
        {
            if Some(&provider.base_url) == base_url.as_ref() {
                if let Some(model) = &model {
                    if !provider.models.contains(model) {
                        provider.models.push(model.clone());
                    }
                }
                provider.selected_model.clone_from(&model);
                if api_key.is_some() {
                    provider.api_key = api_key.clone();
                }
            } else {
                self.selected_provider = None;
            }
        }
        self.base_url = base_url;
        self.model = model;
        if api_key.is_some() {
            self.api_key = api_key;
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let legacy = if Some(path) == config_path().as_deref() {
            legacy_config_path()
        } else {
            None
        };
        Self::load_with_fallback(path, legacy.as_deref())
    }

    fn load_with_fallback(path: &Path, legacy: Option<&Path>) -> Result<Self> {
        let path = if !path.try_exists()? {
            match legacy {
                Some(legacy) => legacy,
                None => return Ok(Self::default()),
            }
        } else {
            path
        };
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let prefs: Self = serde_json::from_str(&read_text(path, 256 * 1024)?)?;
        prefs.validate()?;
        Ok(prefs)
    }

    fn validate(&self) -> Result<()> {
        ai::user_agent(self.user_agent.as_deref())?;
        ensure!(self.providers.len() <= 32, "At most 32 providers");
        let mut names = std::collections::BTreeSet::new();
        for provider in &self.providers {
            provider.validate()?;
            ensure!(names.insert(&provider.name), "Duplicate provider name");
        }
        ensure!(
            self.selected_provider
                .as_ref()
                .is_none_or(|n| names.contains(n)),
            "Unknown selected provider"
        );
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if let Some(base) = &self.base_url {
            ai::endpoint(base)?;
        }
        fs::create_dir_all(path.parent().context("settings parent directory")?)?;
        ensure!(
            !path.is_symlink(),
            "settings file must not be a symbolic link"
        );
        // User-private local settings; never copied into a workspace or export.
        crate::workspace::write_json(path, self)
    }

    pub fn merge_ai(&self, options: &mut AiOptions, explicit_base: bool, explicit_model: bool) {
        if options.api.is_none() {
            options.api = self.api;
        }
        if options.user_agent.is_none() {
            options.user_agent.clone_from(&self.user_agent);
        }
        if !explicit_base {
            if let Some(provider) = self
                .providers
                .iter()
                .find(|p| Some(&p.name) == self.selected_provider.as_ref())
            {
                options.base_url.clone_from(&provider.base_url);
                options.api_key_env.clone_from(&provider.api_key_env);
                if !explicit_model {
                    options.model = provider
                        .selected_model
                        .clone()
                        .or_else(|| provider.models.first().cloned());
                }
                options.session_key.clone_from(&provider.api_key);
                return;
            }
        }
        if !explicit_base {
            if let Some(base) = &self.base_url {
                options.base_url.clone_from(base);
            }
        }
        if !explicit_model {
            options.model = self.model.clone();
        }
        if self
            .base_url
            .as_ref()
            .is_some_and(|base| base == &options.base_url)
        {
            options.session_key.clone_from(&self.api_key);
        } else if self.base_url.is_some() {
            // An explicit unrelated endpoint must not inherit the previous API's key.
            options.session_key = None;
        }
    }
}

pub fn suggested_user() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut paths = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        paths.push(PathBuf::from(appdata).join("Rime"));
    }
    if let Some(home) = home {
        paths.extend(
            [
                "Library/Rime",
                ".local/share/fcitx5/rime",
                ".config/ibus/rime",
                ".config/fcitx/rime",
            ]
            .map(|p| home.join(p)),
        );
    }
    paths.into_iter().find(|p| p.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_settings_are_preserved_and_new_settings_take_priority() {
        let temp = tempfile::tempdir().unwrap();
        let legacy = temp.path().join("old/settings.json");
        let current = temp.path().join(".rime-assistant/settings.json");
        let original = Preferences {
            model: Some("legacy-model".into()),
            api_key: Some("local-secret".into()),
            last_workspace: Some(temp.path().join("existing-workspace")),
            ..Default::default()
        };
        original.save(&legacy).unwrap();
        let old_bytes = fs::read(&legacy).unwrap();
        let mut loaded = Preferences::load_with_fallback(&current, Some(&legacy)).unwrap();
        assert_eq!(loaded.api_key.as_deref(), Some("local-secret"));
        assert_eq!(loaded.last_workspace, original.last_workspace);
        assert!(!current.exists(), "reading must not migrate files");
        loaded.model = Some("current-model".into());
        loaded.save(&current).unwrap();
        assert_eq!(fs::read(&legacy).unwrap(), old_bytes);
        assert_eq!(
            Preferences::load_with_fallback(&current, Some(&legacy))
                .unwrap()
                .model
                .as_deref(),
            Some("current-model")
        );
        fs::write(&current, "invalid").unwrap();
        assert!(Preferences::load_with_fallback(&current, Some(&legacy)).is_err());
        fs::remove_file(&current).unwrap();
        fs::write(&legacy, "invalid").unwrap();
        assert!(Preferences::load_with_fallback(&current, Some(&legacy)).is_err());
    }
}
