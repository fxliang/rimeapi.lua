use crate::i18n::text as t;
use crate::{
    ai::AiOptions,
    preferences::{self, Preferences, Provider},
    ui::{printable, Screen},
};
use anyhow::{ensure, Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use std::collections::BTreeMap;

/// In-memory fallback credentials are scoped to provider, endpoint and key variable.
#[derive(Default)]
pub struct Sessions(BTreeMap<String, SessionKey>);

struct SessionKey {
    base_url: String,
    api_key_env: String,
    key: String,
}

impl Sessions {
    fn insert(&mut self, provider: &Provider, key: String) {
        self.0.insert(
            provider.name.clone(),
            SessionKey {
                base_url: provider.base_url.clone(),
                api_key_env: provider.api_key_env.clone(),
                key,
            },
        );
    }

    fn key(&self, provider: &Provider) -> Option<&str> {
        self.0
            .get(&provider.name)
            .filter(|cached| {
                cached.base_url == provider.base_url && cached.api_key_env == provider.api_key_env
            })
            .map(|cached| cached.key.as_str())
    }

    fn remember(&mut self, provider: &Provider, options: &AiOptions) {
        if provider.base_url == options.base_url && provider.api_key_env == options.api_key_env {
            if let Some(key) = &options.session_key {
                self.insert(provider, key.clone());
            } else {
                self.0.remove(&provider.name);
            }
        }
    }

    fn activate(&self, provider: &Provider, options: &mut AiOptions) {
        options.base_url.clone_from(&provider.base_url);
        options.api_key_env.clone_from(&provider.api_key_env);
        options.model = provider
            .selected_model
            .clone()
            .or_else(|| provider.models.first().cloned());
        options.session_key = provider
            .api_key
            .clone()
            .or_else(|| self.key(provider).map(str::to_owned));
    }
}

fn area(full: Rect) -> Rect {
    let width = full.width.saturating_sub(4).min(100);
    let height = full.height.saturating_sub(2).min(24);
    Rect::new(
        full.x + (full.width - width) / 2,
        full.y + (full.height - height) / 2,
        width,
        height,
    )
}

fn draw(
    screen: &mut Screen,
    title: &str,
    entries: &[String],
    selected: usize,
    footer: &str,
) -> Result<()> {
    let mut state = ListState::default().with_selected((!entries.is_empty()).then_some(selected));
    screen.draw(|frame| {
        let popup = area(frame.area());
        frame.render_widget(Clear, popup);
        let chunks = Layout::vertical([Constraint::Min(2), Constraint::Length(5)]).split(popup);
        frame.render_stateful_widget(
            List::new(entries.iter().map(|e| ListItem::new(printable(e))))
                .highlight_style(Style::default().fg(Color::Cyan))
                .highlight_symbol("> ")
                .block(Block::default().borders(Borders::ALL).title(t(title))),
            chunks[0],
            &mut state,
        );
        frame.render_widget(
            Paragraph::new(printable(t(footer)))
                .wrap(Wrap { trim: false })
                .block(Block::default().borders(Borders::ALL)),
            chunks[1],
        );
    })?;
    Ok(())
}

pub fn choose(
    screen: &mut Screen,
    title: &str,
    entries: &[String],
    mut selected: usize,
    footer: &str,
) -> Result<Option<usize>> {
    selected = selected.min(entries.len().saturating_sub(1));
    loop {
        draw(screen, title, entries, selected, footer)?;
        let event = event::read()?;
        if crate::ui::suspend(&event, screen)? {
            continue;
        }
        let Event::Key(key) = event else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match key.code {
            KeyCode::Esc => return Ok(None),
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Down => selected = (selected + 1).min(entries.len().saturating_sub(1)),
            KeyCode::Enter if !entries.is_empty() => return Ok(Some(selected)),
            _ => {}
        }
    }
}

fn edit(
    screen: &mut Screen,
    existing: Option<&Provider>,
    session: Option<&str>,
    reserved_names: &[String],
) -> Result<Option<(Provider, Option<String>)>> {
    let mut values = if let Some(p) = existing {
        vec![
            p.name.clone(),
            p.base_url.clone(),
            p.api_key_env.clone(),
            p.models.join(", "),
            existing
                .and_then(|p| p.api_key.clone())
                .or_else(|| session.map(str::to_owned))
                .unwrap_or_default(),
        ]
    } else {
        vec![
            String::new(),
            "https://api.openai.com/v1".into(),
            "OPENAI_API_KEY".into(),
            String::new(),
            String::new(),
        ]
    };
    let mut focus = 0;
    let mut changed_key = false;
    let mut status = t(
        "Tab/↑↓ field | type/paste | Ctrl+U clear | select Save + Enter | Ctrl+S save | Esc cancel",
    )
    .to_string();
    loop {
        let labels = [
            "Provider name",
            "Base URL",
            "Key environment variable (optional override)",
            "Model IDs (comma separated)",
            "API Key (saved locally, masked)",
        ];
        let mut entries = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                format!(
                    "{}\n  {}",
                    t(labels[i]),
                    if i == 4 {
                        if v.is_empty() {
                            t("<environment / no session key>")
                        } else {
                            "********"
                        }
                    } else {
                        v
                    }
                )
            })
            .collect::<Vec<_>>();
        entries.push(t("[ Save provider ] — Enter").into());
        draw(screen, "Provider form", &entries, focus, &status)?;
        let event = event::read()?;
        if crate::ui::suspend(&event, screen)? {
            continue;
        }
        if let Event::Paste(text) = &event {
            if focus < values.len() && values[focus].len() + text.len() <= 4096 {
                values[focus].extend(text.chars().filter(|c| !c.is_control()));
                if focus == 4 {
                    changed_key = true;
                }
            }
            continue;
        }
        let Event::Key(key) = event else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let save = crate::ui::submit_key(&key) || (key.code == KeyCode::Enter && focus == 5);
        match key.code {
            KeyCode::Esc => return Ok(None),
            _ if save => {
                let models = values[3]
                    .split(',')
                    .map(str::trim)
                    .map(String::from)
                    .collect::<Vec<_>>();
                let selected_model = existing
                    .and_then(|p| p.selected_model.clone())
                    .filter(|m| models.contains(m))
                    .or_else(|| models.first().cloned());
                let same_endpoint = existing.is_some_and(|p| p.base_url == values[1].trim());
                let provider = Provider {
                    name: values[0].trim().into(),
                    base_url: values[1].trim().into(),
                    api_key_env: values[2].trim().into(),
                    models,
                    selected_model,
                    api_key: ((existing.is_none() || same_endpoint || changed_key)
                        && !values[4].is_empty())
                    .then(|| values[4].clone()),
                };
                let valid = provider.validate().and_then(|()| {
                    ensure!(
                        !reserved_names.contains(&provider.name),
                        "Provider name already exists; use a different name"
                    );
                    Ok(())
                });
                match valid {
                    Ok(()) => {
                        return Ok(Some((
                            provider,
                            if changed_key || (session.is_some() && same_endpoint) {
                                Some(values[4].clone())
                            } else {
                                None
                            },
                        )));
                    }
                    Err(error) => status = format!("{error:#}"),
                }
            }
            KeyCode::Tab | KeyCode::Down | KeyCode::Enter => focus = (focus + 1) % 6,
            KeyCode::BackTab | KeyCode::Up => focus = (focus + 5) % 6,
            KeyCode::Char('u')
                if focus < values.len() && key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                values[focus].clear();
                if focus == 4 {
                    changed_key = true;
                }
            }
            KeyCode::Backspace if focus < values.len() => {
                values[focus].pop();
                if focus == 4 {
                    changed_key = true;
                }
            }
            KeyCode::Char(c)
                if focus < values.len()
                    && !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !c.is_control()
                    && values[focus].len() + c.len_utf8() <= 4096 =>
            {
                values[focus].push(c);
                if focus == 4 {
                    changed_key = true;
                }
            }
            _ => {}
        }
    }
}

fn seed(prefs: &mut Preferences, options: &AiOptions) {
    if !prefs
        .providers
        .iter()
        .any(|p| p.base_url == options.base_url && p.api_key_env == options.api_key_env)
    {
        if let Some(model) = options.model.as_ref().filter(|m| !m.is_empty()) {
            let mut name = "Current API".to_string();
            while prefs.providers.iter().any(|p| p.name == name) {
                name.push('_');
            }
            prefs.providers.push(Provider {
                name,
                base_url: options.base_url.clone(),
                api_key_env: options.api_key_env.clone(),
                models: vec![model.clone()],
                selected_model: Some(model.clone()),
                api_key: None,
            });
        }
    }
}

pub fn manage(
    screen: &mut Screen,
    options: &mut AiOptions,
    sessions: &mut Sessions,
    models_only: bool,
) -> Result<bool> {
    let path = preferences::config_path().context("No settings directory")?;
    let mut prefs = Preferences::load(&path)?;
    seed(&mut prefs, options);
    let active = prefs
        .providers
        .iter()
        .find(|p| {
            Some(&p.name) == prefs.selected_provider.as_ref()
                && p.base_url == options.base_url
                && p.api_key_env == options.api_key_env
        })
        .or_else(|| {
            prefs
                .providers
                .iter()
                .find(|p| p.base_url == options.base_url && p.api_key_env == options.api_key_env)
        });
    if let Some(p) = active {
        sessions.remember(p, options);
    }
    if models_only {
        let choices = prefs
            .providers
            .iter()
            .flat_map(|p| p.models.iter().map(move |m| (p.name.clone(), m.clone())))
            .collect::<Vec<_>>();
        if choices.is_empty() {
            return manage(screen, options, sessions, false);
        }
        let labels = choices
            .iter()
            .map(|(p, m)| format!("{p} / {m}"))
            .collect::<Vec<_>>();
        if let Some(index) = choose(screen, "Choose model / provider", &labels, 0, "↑↓ choose | Enter activate | Esc cancel\n/provider to add or edit providers and models")? {
            let (name, model) = &choices[index];
            let provider = prefs.providers.iter_mut().find(|p| &p.name == name).unwrap();
            provider.selected_model = Some(model.clone());
            return activate(prefs, name.clone(), &path, options, sessions);
        }
        return Ok(false);
    }
    loop {
        let mut labels = prefs
            .providers
            .iter()
            .map(|p| format!("{} — {}\n  {}", p.name, p.models.join(", "), p.base_url))
            .collect::<Vec<_>>();
        labels.push(t("+ Add provider").into());
        let Some(index) = choose(screen, "Providers", &labels, 0, "↑↓ choose | Enter provider actions | Esc close\nEach provider has independent models and session key")? else { return Ok(false); };
        if index == prefs.providers.len() {
            let names = prefs
                .providers
                .iter()
                .map(|p| p.name.clone())
                .collect::<Vec<_>>();
            if let Some((provider, key)) = edit(screen, None, None, &names)? {
                if prefs.providers.iter().any(|p| p.name == provider.name) {
                    continue;
                }
                ensure!(prefs.providers.len() < 32, "At most 32 providers");
                prefs.providers.push(provider.clone());
                prefs.save(&path)?;
                if let Some(key) = key {
                    sessions.insert(&provider, key);
                }
            }
            continue;
        }
        let name = prefs.providers[index].name.clone();
        let actions = vec![
            t("Use provider / choose model").into(),
            t("Edit provider and model IDs").into(),
        ];
        match choose(
            screen,
            &crate::ui_format!("Provider: {name}", "供应商：{name}", "供應商：{name}"),
            &actions,
            0,
            "Enter select | Esc back",
        )? {
            Some(0) => {
                let models = prefs.providers[index].models.clone();
                if let Some(i) = choose(
                    screen,
                    "Choose model",
                    &models,
                    0,
                    "Enter activate | Esc back",
                )? {
                    prefs.providers[index].selected_model = Some(models[i].clone());
                    return activate(prefs, name, &path, options, sessions);
                }
            }
            Some(1) => {
                let p = &prefs.providers[index];
                let key = sessions.key(p);
                let names = prefs
                    .providers
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != index)
                    .map(|(_, p)| p.name.clone())
                    .collect::<Vec<_>>();
                if let Some((provider, key)) = edit(screen, Some(p), key, &names)? {
                    if prefs
                        .providers
                        .iter()
                        .enumerate()
                        .any(|(i, p)| i != index && p.name == provider.name)
                    {
                        continue;
                    }
                    let new_name = provider.name.clone();
                    // Never transfer an old credential to a changed endpoint without re-entry.
                    prefs.providers[index] = provider.clone();
                    if prefs.selected_provider.as_ref() == Some(&name) {
                        prefs.selected_provider = Some(new_name.clone());
                    }
                    prefs.save(&path)?;
                    sessions.0.remove(&name);
                    if let Some(key) = key {
                        sessions.insert(&provider, key);
                    }
                }
            }
            _ => {}
        }
    }
}

fn activate(
    mut prefs: Preferences,
    name: String,
    path: &std::path::Path,
    options: &mut AiOptions,
    sessions: &Sessions,
) -> Result<bool> {
    prefs.selected_provider = Some(name.clone());
    let provider = prefs.providers.iter().find(|p| p.name == name).unwrap();
    prefs.base_url = Some(provider.base_url.clone());
    prefs.model.clone_from(&provider.selected_model);
    prefs.save(path)?;
    sessions.activate(provider, options);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_roundtrip_legacy_and_validation() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"base_url":"https://legacy.example/v1","model":"old"}"#,
        )
        .unwrap();
        let mut prefs = Preferences::load(&path).unwrap();
        assert!(prefs.providers.is_empty());
        let mut options = AiOptions {
            base_url: "https://default.example/v1".into(),
            model: None,
            api_key_env: "OPENAI_API_KEY".into(),
            skills: vec![],
            session_key: None,
            user_agent: None,
            api: None,
        };
        prefs.merge_ai(&mut options, false, false);
        assert_eq!(options.model.as_deref(), Some("old"));
        seed(&mut prefs, &options);
        prefs.selected_provider = Some(prefs.providers[0].name.clone());
        prefs.providers[0].models.push("new".into());
        prefs.providers[0].selected_model = Some("new".into());
        prefs.save(&path).unwrap();
        Preferences::load(&path)
            .unwrap()
            .merge_ai(&mut options, false, false);
        assert_eq!(options.model.as_deref(), Some("new"));
        prefs.set_current(
            Some("https://legacy.example/v1".into()),
            Some("third".into()),
            None,
        );
        assert!(prefs.providers[0].models.contains(&"third".into()));
        prefs.set_current(
            Some("https://other.example/v1".into()),
            Some("fourth".into()),
            None,
        );
        assert!(prefs.selected_provider.is_none());
        prefs.providers.push(prefs.providers[0].clone());
        assert!(prefs.save(&path).is_err());
        prefs.providers.pop();
        prefs.providers[0].selected_model = Some("missing".into());
        assert!(prefs.save(&path).is_err());
        prefs.providers[0].selected_model = None;
        prefs.providers[0].models.push("third".into());
        assert!(prefs.save(&path).is_err());
    }
    #[test]
    fn keys_are_scoped_to_provider_and_endpoint() {
        let mut sessions = Sessions::default();
        let mut p = Provider {
            name: "A".into(),
            base_url: "https://a.example/v1".into(),
            api_key_env: "A_KEY".into(),
            models: vec!["one".into(), "two".into()],
            selected_model: Some("two".into()),
            api_key: None,
        };
        let mut options = AiOptions {
            base_url: p.base_url.clone(),
            model: None,
            api_key_env: p.api_key_env.clone(),
            skills: vec![],
            session_key: Some("secret-a".into()),
            user_agent: None,
            api: None,
        };
        sessions.remember(&p, &options);
        sessions.activate(&p, &mut options);
        assert_eq!(options.model.as_deref(), Some("two"));
        assert_eq!(options.session_key.as_deref(), Some("secret-a"));
        p.name = "B".into();
        sessions.activate(&p, &mut options);
        assert!(options.session_key.is_none());
        p.name = "A".into();
        p.base_url = "https://changed.example/v1".into();
        sessions.activate(&p, &mut options);
        assert!(options.session_key.is_none());
    }

    #[test]
    fn saved_provider_keys_restore_without_a_session_and_clear_on_keyless_switch() {
        let mut sessions = Sessions::default();
        let mut provider = Provider {
            name: "A".into(),
            base_url: "https://a.example/v1".into(),
            api_key_env: "A_KEY".into(),
            models: vec!["a-one".into(), "a-two".into()],
            selected_model: Some("a-two".into()),
            api_key: Some("saved-a".into()),
        };
        let mut options = AiOptions {
            base_url: provider.base_url.clone(),
            model: None,
            api_key_env: provider.api_key_env.clone(),
            session_key: Some("stale-cache-a".into()),
            skills: vec![],
            user_agent: None,
            api: None,
        };
        sessions.remember(&provider, &options);
        sessions.activate(&provider, &mut options);
        assert_eq!(options.session_key.as_deref(), Some("saved-a"));
        assert_eq!(options.model.as_deref(), Some("a-two"));

        provider.name = "B".into();
        provider.base_url = "https://b.example/v1".into();
        provider.api_key_env = "B_KEY".into();
        provider.api_key = Some("saved-b".into());
        Sessions::default().activate(&provider, &mut options);
        assert_eq!(options.session_key.as_deref(), Some("saved-b"));
        assert_eq!(options.api_key_env, "B_KEY");
        provider.name = "C".into();
        provider.api_key = None;
        sessions.activate(&provider, &mut options);
        assert!(options.session_key.is_none());

        provider.name = "A".into();
        provider.base_url = "https://a.example/v1".into();
        provider.api_key_env = "CHANGED_A_KEY".into();
        sessions.activate(&provider, &mut options);
        assert!(
            options.session_key.is_none(),
            "changed key variable must not resurrect cached credentials"
        );
    }
}
