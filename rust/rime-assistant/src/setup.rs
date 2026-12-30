use crate::i18n::text as t;
use crate::{
    ai::{self, AiOptions},
    preferences::{self, Preferences},
    ui::{self, Screen},
    workspace::{Manifest, Workspace},
};
use anyhow::{ensure, Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Layout},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;

const MODE: usize = 0;
const WORKSPACE: usize = 1;
const USER: usize = 2;
const SHARED: usize = 3;
const RUNTIME: usize = 4;
const BASE: usize = 5;
const MODEL: usize = 6;
const KEY: usize = 7;
const USER_AGENT: usize = 8;
const API: usize = 9;
const CONTINUE: usize = 10;

pub struct Startup {
    pub workspace: Option<PathBuf>,
    pub runtime: Option<PathBuf>,
    pub lua: Option<PathBuf>,
    pub ai: AiOptions,
    pub explicit_base: bool,
    pub explicit_model: bool,
    pub timeout: u64,
}

pub struct Launch {
    pub workspace: Workspace,
    pub runtime: PathBuf,
    pub options: AiOptions,
    pub notice: Option<String>,
}

fn display_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn expanded(path: &str) -> PathBuf {
    if path == "~" || path.starts_with("~/") {
        if let Some(home) = preferences::home_dir() {
            return home.join(path.strip_prefix("~/").unwrap_or(""));
        }
    }
    PathBuf::from(path)
}

pub fn start(mut input: Startup) -> Result<()> {
    let config = preferences::config_path();
    let loaded = config.as_deref().map(Preferences::load).transpose();
    let (prefs, warning) = match loaded {
        Ok(p) => (p.unwrap_or_default(), None),
        Err(e) => (
            Preferences::default(),
            Some(format!("Cannot load settings (will not overwrite): {e:#}")),
        ),
    };
    crate::i18n::set(prefs.language);
    prefs.merge_ai(&mut input.ai, input.explicit_base, input.explicit_model);
    let runtime = input
        .runtime
        .or_else(|| {
            prefs
                .runtime
                .clone()
                .filter(|p| p.join("schema_tester.lua").is_file())
        })
        .or_else(|| crate::runtime(None).ok())
        .unwrap_or(std::env::current_dir()?);
    let root = input.workspace.or(prefs.last_workspace);
    let root = match root {
        Some(root) => root,
        None => crate::default_workspace()?,
    };
    let workspace = root
        .join("workspace.json")
        .is_file()
        .then(|| Workspace::open(&root))
        .transpose()?;
    let mut session = ui::Session::new()?;
    crate::tui::run(
        &mut session.screen,
        workspace,
        runtime,
        input.lua,
        input.ai,
        input.timeout,
        warning,
    )
}

pub fn configure(
    screen: &mut Screen,
    hint: Option<PathBuf>,
    runtime: PathBuf,
    options: AiOptions,
    directories: bool,
) -> Result<Option<Launch>> {
    let mut prefs = preferences::config_path()
        .as_deref()
        .map(Preferences::load)
        .transpose()?
        .unwrap_or_default();
    if let Some(root) = hint
        .as_ref()
        .filter(|root| root.join("workspace.json").is_file())
    {
        let manifest: Manifest = serde_json::from_slice(&fs::read(root.join("workspace.json"))?)?;
        prefs.user_source = Some(manifest.source_user);
        prefs.shared_source = Some(manifest.source_shared);
    }
    launcher(screen, hint, runtime, options, prefs, directories)
}

struct Form {
    values: Vec<String>,
    options: AiOptions,
    new: bool,
    api_only: bool,
    directories: bool,
    focus: usize,
    editing: Option<(String, bool)>,
    key_override: bool,
    status: String,
    picker: Option<Picker>,
}

impl Form {
    fn new(options: AiOptions, api_only: bool) -> Self {
        let mut values = vec![String::new(); CONTINUE + 1];
        values[BASE] = options.base_url.clone();
        values[MODEL] = options.model.clone().unwrap_or_default();
        values[KEY] = options.session_key.clone().unwrap_or_default();
        values[USER_AGENT] = options.user_agent.clone().unwrap_or_default();
        values[API] = options.api.unwrap_or_default().name().into();
        let key_override = options.session_key.is_some();
        Self {
            values,
            options,
            new: true,
            api_only,
            directories: false,
            focus: if api_only { BASE } else { MODE },
            editing: None,
            key_override,
            status: t("Sources unchanged. API key is saved locally, never in the workspace.")
                .into(),
            picker: None,
        }
    }

    fn fields(&self) -> Vec<usize> {
        if self.api_only {
            vec![BASE, MODEL, KEY, USER_AGENT, API, CONTINUE]
        } else if self.directories {
            vec![USER, SHARED, CONTINUE]
        } else {
            let mut fields = vec![MODE];
            if self.new {
                fields.extend([USER, SHARED]);
            } else {
                fields.push(WORKSPACE);
            }
            fields.push(CONTINUE);
            fields
        }
    }

    fn next(&mut self, delta: isize) {
        let fields = self.fields();
        let i = fields.iter().position(|&f| f == self.focus).unwrap_or(0);
        self.focus = fields[(i as isize + delta).rem_euclid(fields.len() as isize) as usize];
    }

    fn edit(&mut self) {
        self.editing = Some((self.values[self.focus].clone(), self.key_override));
    }

    fn options(&self) -> Result<AiOptions> {
        ai::endpoint(&self.values[BASE])?;
        let mut options = self.options.clone();
        options.base_url.clone_from(&self.values[BASE]);
        options.model =
            (!self.values[MODEL].trim().is_empty()).then(|| self.values[MODEL].trim().to_string());
        options.session_key = self.key_override.then(|| self.values[KEY].clone());
        ai::user_agent(Some(&self.values[USER_AGENT]))?;
        options.user_agent = (!self.values[USER_AGENT].trim().is_empty())
            .then(|| self.values[USER_AGENT].trim().to_string());
        options.api = Some(ai::Api::parse(&self.values[API])?);
        Ok(options)
    }

    fn preferences(&self, ws: &Workspace, runtime: &Path) -> Preferences {
        Preferences {
            last_workspace: Some(ws.root.clone()),
            user_source: Some(ws.manifest.source_user.clone()),
            shared_source: Some(ws.manifest.source_shared.clone()),
            runtime: Some(runtime.to_path_buf()),
            base_url: Some(self.values[BASE].clone()),
            model: (!self.values[MODEL].trim().is_empty())
                .then(|| self.values[MODEL].trim().to_string()),
            api_key: (!self.values[KEY].is_empty()).then(|| self.values[KEY].clone()),
            user_agent: (!self.values[USER_AGENT].trim().is_empty())
                .then(|| self.values[USER_AGENT].trim().to_string()),
            api: ai::Api::parse(&self.values[API]).ok(),
            ..Default::default()
        }
    }

    fn draw(&mut self, screen: &mut Screen, busy: bool) -> Result<()> {
        if let Some(picker) = &mut self.picker {
            return picker.draw(screen);
        }
        let fields = self.fields();
        let labels = [
            "Mode",
            "Workspace directory",
            "User source directory",
            "Shared source directory",
            "Test tools directory (contains schema_tester.lua)",
            "API Base URL",
            "Model",
            "API Key (saved locally, masked)",
            "User-Agent (blank = default; custom sent verbatim, include /version if required)",
            "API (Enter toggles chat-completions / responses)",
            "Continue",
        ];
        let path_width = screen.size()?.width.saturating_sub(8) as usize;
        let items = fields
            .iter()
            .map(|&i| {
                let value = match i {
                    MODE => {
                        if self.new {
                            t("Create a NEW copied workspace").into()
                        } else {
                            t("Open an EXISTING workspace").into()
                        }
                    }
                    KEY if !self.values[KEY].is_empty() => "********".into(),
                    KEY if !self.key_override => {
                        crate::ui_format!(
                            "<from {} if set; Enter to type>",
                            "<读取 {}（若已设置）；Enter 输入>",
                            "<讀取 {}（若已設定）；Enter 輸入>",
                            self.options.api_key_env
                        )
                    }
                    KEY => t("<no key; local API without authentication>").into(),
                    CONTINUE => {
                        if self.api_only {
                            t("[ Save API settings ] — Enter").into()
                        } else if self.directories {
                            t("[ Use these directories ] — Enter").into()
                        } else if self.new {
                            t("[ Create workspace ] — Enter").into()
                        } else {
                            t("[ Open workbench ] — Enter").into()
                        }
                    }
                    _ if self.values[i].is_empty() => t("<choose or enter>").into(),
                    WORKSPACE | USER | SHARED | RUNTIME if self.editing.is_none() => {
                        ui::short_path(&expanded(&self.values[i]), path_width)
                    }
                    _ => self.values[i].clone(),
                };
                ListItem::new(format!(
                    "{}{}\n  {}",
                    if self.editing.is_some() && self.focus == i {
                        t("[editing] ")
                    } else {
                        ""
                    },
                    t(labels[i]),
                    ui::printable(&value)
                ))
            })
            .collect::<Vec<_>>();
        let mut selected =
            ListState::default().with_selected(fields.iter().position(|&f| f == self.focus));
        let status = ui::printable(&self.status);
        screen.draw(|frame| {
            let footer = if frame.area().width < 60 { 8 } else { 5 };
            let areas = Layout::vertical([Constraint::Length(4), Constraint::Min(4), Constraint::Length(footer)]).split(frame.area());
            frame.render_widget(Paragraph::new(t(if self.api_only { "API settings\nKey is saved locally, never in the workspace or exports." } else { "Workspaces are managed inside ~/.rime-assistant/workspaces/; test tools are auto-detected.\nSources are copied, never overwritten. File isolation is NOT OS sandboxing." })).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title(t(if self.api_only { "API settings" } else { "Rime assistant setup" }))), areas[0]);
            frame.render_stateful_widget(List::new(items).highlight_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)).highlight_symbol("> ").block(Block::default().borders(Borders::ALL).title(t(if busy { "Copying / opening… wait for completion" } else { "Directories / schema / provider" }))), areas[1], &mut selected);
            frame.render_widget(Paragraph::new(crate::ui_format!("{status}\nTab/↑↓ move | Enter choose | Ctrl+S save\nEdit: Ctrl+U clear | Enter OK | Esc cancel", "{status}\nTab/↑↓ 移动 | Enter 选择 | Ctrl+S 保存\n编辑：Ctrl+U 清空 | Enter 确认 | Esc 取消", "{status}\nTab/↑↓ 移動 | Enter 選擇 | Ctrl+S 儲存\n編輯：Ctrl+U 清空 | Enter 確認 | Esc 取消")).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL)), areas[2]);
        })?;
        Ok(())
    }

    /// Returns true when the user requests Continue. Esc/q are handled by caller.
    fn event(&mut self, event: Event) -> Result<bool> {
        if let Some(mut picker) = self.picker.take() {
            match picker.event(event)? {
                PickAction::Cancel => {}
                PickAction::Pending => self.picker = Some(picker),
                PickAction::Selected(value) => {
                    self.values[self.focus] = if self.focus == WORKSPACE && self.new {
                        let old = expanded(&self.values[WORKSPACE]);
                        let name = if old.exists() {
                            new_name()
                        } else {
                            old.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(new_name)
                        };
                        display_path(&PathBuf::from(value).join(name))
                    } else {
                        value
                    };
                }
            }
            return Ok(false);
        }
        if let Event::Paste(text) = &event {
            if self.editing.is_none()
                && matches!(
                    self.focus,
                    WORKSPACE | USER | SHARED | RUNTIME | BASE | MODEL | KEY | USER_AGENT | API
                )
            {
                self.edit();
                self.values[self.focus].clear();
            }
            if self.editing.is_some() {
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                if self.values[self.focus].len() + text.len() <= 4096 {
                    self.values[self.focus].push_str(&text);
                    if self.focus == KEY {
                        self.key_override = true;
                    }
                }
            }
            return Ok(false);
        }
        let Event::Key(key) = event else {
            return Ok(false);
        };
        if key.kind != KeyEventKind::Press {
            return Ok(false);
        }
        if crate::ui::submit_key(&key) {
            self.editing = None;
            return Ok(true);
        }
        if self.editing.is_some() {
            match key.code {
                KeyCode::Esc => {
                    let (old, key_override) = self.editing.take().unwrap();
                    self.values[self.focus] = old;
                    self.key_override = key_override;
                }
                KeyCode::Enter => {
                    self.editing = None;
                    if matches!(self.focus, WORKSPACE | USER | SHARED | RUNTIME) {
                        self.values[self.focus] =
                            display_path(&std::path::absolute(expanded(&self.values[self.focus]))?);
                    }
                }
                KeyCode::Tab | KeyCode::BackTab => {
                    self.editing = None;
                    if matches!(self.focus, WORKSPACE | USER | SHARED | RUNTIME) {
                        self.values[self.focus] =
                            display_path(&std::path::absolute(expanded(&self.values[self.focus]))?);
                    }
                    self.next(if key.code == KeyCode::Tab { 1 } else { -1 });
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.values[self.focus].clear();
                    if self.focus == KEY {
                        self.key_override = true;
                    }
                }
                KeyCode::Backspace => {
                    self.values[self.focus].pop();
                    if self.focus == KEY {
                        self.key_override = true;
                    }
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !c.is_control()
                        && self.values[self.focus].len() + c.len_utf8() <= 4096 =>
                {
                    self.values[self.focus].push(c);
                    if self.focus == KEY {
                        self.key_override = true;
                    }
                }
                _ => {}
            }
            return Ok(false);
        }
        match key.code {
            KeyCode::Tab | KeyCode::Down => self.next(1),
            KeyCode::BackTab | KeyCode::Up => self.next(-1),
            KeyCode::Char('n') if !self.api_only && !self.directories => self.set_mode(true)?,
            KeyCode::Char('o') if !self.api_only && !self.directories => {
                self.set_mode(false)?;
                self.focus = WORKSPACE;
            }
            KeyCode::Char('e') if self.focus != MODE && self.focus != CONTINUE => self.edit(),
            KeyCode::Enter | KeyCode::Char(' ') => match self.focus {
                MODE => self.set_mode(!self.new)?,
                CONTINUE => return Ok(true),
                API => {
                    self.values[API] = if self.values[API] == "responses" {
                        "chat-completions"
                    } else {
                        "responses"
                    }
                    .into();
                }
                WORKSPACE | USER | SHARED | RUNTIME => {
                    self.picker = Some(Picker::directory(&expanded(&self.values[self.focus]))?)
                }
                _ => self.edit(),
            },
            _ => {}
        }
        Ok(false)
    }

    fn set_mode(&mut self, new: bool) -> Result<()> {
        if new && !self.new && expanded(&self.values[WORKSPACE]).exists() {
            self.values[WORKSPACE] = display_path(&preferences::workspaces_dir()?.join(new_name()));
        }
        self.new = new;
        self.focus = MODE;
        Ok(())
    }

    fn quitting(&self, event: &Event) -> bool {
        self.editing.is_none()
            && self.picker.is_none()
            && matches!(event, Event::Key(k) if k.kind == KeyEventKind::Press && matches!(k.code, KeyCode::Esc | KeyCode::Char('q')))
    }
}

fn new_name() -> String {
    format!(
        "rime-task-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}

fn launcher(
    screen: &mut Screen,
    hint: Option<PathBuf>,
    runtime: PathBuf,
    options: AiOptions,
    prefs: Preferences,
    directories: bool,
) -> Result<Option<Launch>> {
    let mut form = Form::new(options, false);
    form.directories = directories;
    // Directory changes always create a managed workspace. A remembered or
    // explicit workspace may have been deleted together with its parent.
    let root = if directories {
        let workspaces = preferences::workspaces_dir()?;
        let default = workspaces.join("default");
        if default.exists() {
            workspaces.join(new_name())
        } else {
            default
        }
    } else {
        match hint.or(prefs.last_workspace) {
            Some(root) => root,
            None => crate::default_workspace()?,
        }
    };
    let root = std::path::absolute(root)?;
    form.new = directories || !root.join("workspace.json").is_file();
    if directories {
        form.focus = USER;
    }
    form.values[WORKSPACE] = display_path(&root);
    form.values[USER] = prefs
        .user_source
        .or_else(preferences::suggested_user)
        .map(|p| display_path(&p))
        .unwrap_or_default();
    form.values[SHARED] = display_path(&prefs.shared_source.unwrap_or(runtime.join("shared")));
    form.values[RUNTIME] = display_path(&runtime);
    if directories {
        form.status =
            t("Set user/shared directories. Sources are copied; previous workspaces are kept.")
                .into();
    }
    let (tx, rx) = mpsc::channel::<Result<(Workspace, PathBuf)>>();
    let mut busy = false;
    loop {
        if let Ok(result) = rx.try_recv() {
            busy = false;
            match result {
                Ok((ws, runtime)) => {
                    let notice = save_preferences(&form.preferences(&ws, &runtime))
                        .err()
                        .map(|e| format!("Workspace ready; could not save defaults: {e:#}"));
                    return Ok(Some(Launch {
                        workspace: ws,
                        runtime,
                        options: form.options()?,
                        notice,
                    }));
                }
                Err(error) => form.status = format!("{error:#}"),
            }
        }
        form.draw(screen, busy)?;
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        let event = event::read()?;
        if ui::suspend(&event, screen)? {
            continue;
        }
        if busy {
            continue;
        }
        if form.quitting(&event) {
            return Ok(None);
        }
        match form.event(event) {
            Ok(true) => {
                let launch = (|| -> Result<_> {
                    form.options()?;
                    let runtime = std::path::absolute(expanded(&form.values[RUNTIME]))?;
                    ensure!(
                        !form.values[WORKSPACE].trim().is_empty(),
                        "Choose a workspace directory"
                    );
                    if form.new {
                        ensure!(
                            !form.values[USER].is_empty() && !form.values[SHARED].is_empty(),
                            "Choose both user and shared source directories"
                        );
                    }
                    let root = std::path::absolute(expanded(&form.values[WORKSPACE]))?;
                    if form.new
                        && root.starts_with(preferences::workspaces_dir()?)
                    {
                        fs::create_dir_all(root.parent().context("workspace parent")?)?;
                    }
                    let user = expanded(&form.values[USER]);
                    let shared = expanded(&form.values[SHARED]);
                    Ok((runtime, root, user, shared, form.new))
                })();
                match launch {
                    Ok((runtime, root, user, shared, new)) => {
                        let tx = tx.clone();
                        busy = true;
                        std::thread::spawn(move || {
                            let result = std::panic::catch_unwind(|| {
                                let ws = if new { Workspace::init(&root, &user, &shared)? } else { Workspace::open(&root)? };
                                Ok((ws, runtime))
                            }).unwrap_or_else(|_| Err(anyhow::anyhow!("Workspace worker panicked; inspect the destination before retrying.")));
                            let _ = tx.send(result);
                        });
                    }
                    Err(error) => form.status = format!("{error:#}"),
                }
            }
            Ok(false) => {}
            Err(error) => form.status = format!("{error:#}"),
        }
    }
}

fn save_preferences(prefs: &Preferences) -> Result<()> {
    let path = preferences::config_path().context("No user config directory available")?;
    // A malformed or unfamiliar settings file is not silently overwritten.
    let mut saved = Preferences::load(&path)?;
    saved.last_workspace.clone_from(&prefs.last_workspace);
    saved.user_source.clone_from(&prefs.user_source);
    saved.shared_source.clone_from(&prefs.shared_source);
    saved.runtime.clone_from(&prefs.runtime);
    saved.user_agent.clone_from(&prefs.user_agent);
    saved.api = prefs.api;
    saved.set_current(
        prefs.base_url.clone(),
        prefs.model.clone(),
        prefs.api_key.clone(),
    );
    saved.save(&path)
}

pub fn settings(screen: &mut Screen, options: &AiOptions) -> Result<Option<AiOptions>> {
    let mut form = Form::new(options.clone(), true);
    loop {
        form.draw(screen, false)?;
        let event = event::read()?;
        if ui::suspend(&event, screen)? {
            continue;
        }
        if form.quitting(&event) {
            return Ok(None);
        }
        match form.event(event) {
            Ok(true) => match form.options() {
                Ok(options) => {
                    // Apply only after persistence succeeds, so an error can be corrected in place.
                    let result = (|| -> Result<()> {
                        let path = preferences::config_path()
                            .context("No user config directory available")?;
                        let mut prefs = Preferences::load(&path)?;
                        prefs.user_agent.clone_from(&options.user_agent);
                        prefs.api = options.api;
                        prefs.set_current(
                            Some(options.base_url.clone()),
                            options.model.clone(),
                            options.session_key.clone(),
                        );
                        prefs.save(&path)
                    })();
                    match result {
                        Ok(()) => return Ok(Some(options)),
                        Err(e) => form.status = format!("{e:#}"),
                    }
                }
                Err(e) => form.status = format!("{e:#}"),
            },
            Ok(false) => {}
            Err(e) => form.status = format!("{e:#}"),
        }
    }
}

enum PickAction {
    Pending,
    Cancel,
    Selected(String),
}

struct Picker {
    path: PathBuf,
    entries: Vec<String>,
    selected: usize,
    address: Option<String>,
    status: String,
}

impl Picker {
    fn directory(start: &Path) -> Result<Self> {
        let mut path = if start.as_os_str().is_empty() {
            std::env::current_dir()?
        } else {
            std::path::absolute(start)?
        };
        while !path.is_dir() {
            ensure!(path.pop(), "No existing parent directory");
        }
        let mut picker = Self {
            path,
            entries: vec![],
            selected: 0,
            address: None,
            status: String::new(),
        };
        picker.reload()?;
        Ok(picker)
    }

    fn reload(&mut self) -> Result<()> {
        let path = &self.path;
        let mut entries = Vec::new();
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                entries.push(
                    entry
                        .file_name()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("Non-UTF8 directory name"))?,
                );
            }
            ensure!(
                entries.len() <= 2000,
                "Too many directories; use Ctrl+L to enter a narrower location"
            );
        }
        entries.sort_by_key(|a| a.to_lowercase());
        if path.parent().is_some() {
            entries.insert(0, "..".into());
        }
        entries.insert(0, t("[ Use this directory ]").into());
        self.entries = entries;
        self.selected = 0;
        Ok(())
    }

    fn navigate(&mut self, path: PathBuf) {
        let path = match path.canonicalize() {
            Ok(path) => path,
            Err(e) => {
                self.status = format!("Cannot open directory: {e}");
                return;
            }
        };
        let old = std::mem::replace(&mut self.path, path);
        if let Err(e) = self.reload() {
            self.path = old;
            self.status = format!("{e:#}");
        } else {
            self.status.clear();
        }
    }

    fn draw(&mut self, screen: &mut Screen) -> Result<()> {
        let path = self
            .address
            .clone()
            .unwrap_or_else(|| display_path(&self.path));
        let items = self
            .entries
            .iter()
            .map(|s| ListItem::new(ui::printable(s)))
            .collect::<Vec<_>>();
        let mut state =
            ListState::default().with_selected((!items.is_empty()).then_some(self.selected));
        screen.draw(|frame| {
            let areas = Layout::vertical([Constraint::Length(4), Constraint::Min(3), Constraint::Length(5)]).split(frame.area());
            let shown = if self.address.is_some() { path.clone() } else { ui::short_path(Path::new(&path), areas[0].width.saturating_sub(4) as usize) };
            frame.render_widget(Paragraph::new(ui::printable(&ui::display_path(Path::new(&shown)))).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title(t("Choose directory"))), areas[0]);
            frame.render_stateful_widget(List::new(items).highlight_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)).highlight_symbol("> ").block(Block::default().borders(Borders::ALL)), areas[1], &mut state);
            frame.render_widget(Paragraph::new(ui::printable(&crate::ui_format!("{}\n↑↓/Tab move | Enter choose/open\nPaste/Ctrl+L path | Backspace up | Esc back", "{}\n↑↓/Tab 移动 | Enter 选择/打开\n粘贴/Ctrl+L 路径 | Backspace 上级 | Esc 返回", "{}\n↑↓/Tab 移動 | Enter 選擇/開啟\n貼上/Ctrl+L 路徑 | Backspace 上層 | Esc 返回", self.status))).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL)), areas[2]);
        })?;
        Ok(())
    }

    fn event(&mut self, event: Event) -> Result<PickAction> {
        if let Event::Paste(text) = &event {
            if self.address.is_none() {
                self.address = Some(String::new());
            }
            if let Some(address) = &mut self.address {
                if address.len() + text.len() <= 4096 {
                    address.extend(text.chars().filter(|c| !c.is_control()));
                }
            }
            return Ok(PickAction::Pending);
        }
        let Event::Key(key) = event else {
            return Ok(PickAction::Pending);
        };
        if key.kind != KeyEventKind::Press {
            return Ok(PickAction::Pending);
        }
        if let Some(address) = &mut self.address {
            match key.code {
                KeyCode::Esc => self.address = None,
                KeyCode::Enter => {
                    let path = expanded(address);
                    let path = if path.is_absolute() {
                        path
                    } else {
                        self.path.join(path)
                    };
                    self.address = None;
                    self.navigate(path);
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    address.clear()
                }
                KeyCode::Backspace => {
                    address.pop();
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !c.is_control()
                        && address.len() + c.len_utf8() <= 4096 =>
                {
                    address.push(c)
                }
                _ => {}
            }
            return Ok(PickAction::Pending);
        }
        match key.code {
            KeyCode::Esc => return Ok(PickAction::Cancel),
            KeyCode::Up | KeyCode::BackTab => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => {
                self.selected = (self.selected + 1).min(self.entries.len().saturating_sub(1))
            }
            KeyCode::Char('l') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.address = Some(display_path(&self.path))
            }
            KeyCode::Backspace => {
                if let Some(parent) = self.path.parent() {
                    self.navigate(parent.to_path_buf());
                }
            }
            KeyCode::Char(' ') => return Ok(PickAction::Selected(display_path(&self.path))),
            KeyCode::Enter => {
                if self.selected == 0 {
                    return Ok(PickAction::Selected(display_path(&self.path)));
                }
                if let Some(name) = self.entries.get(self.selected).cloned() {
                    self.navigate(self.path.join(name));
                }
            }
            _ => {}
        }
        Ok(PickAction::Pending)
    }
}
