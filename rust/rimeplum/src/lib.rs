use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mlua::{Lua, LuaSerdeExt, Result as LuaResult, Table, Value};
use rime_plum::{
    catalog::{整理名錄條目, 配方分類},
    deploy::部署輸入法固件,
    download::{下載參數, 下載進度, 下載進度回調, 下載階段},
    manifest::{創建配方模板, 工作區配置, 處方步驟},
    prescription::{安裝源, 展開處方計劃, 處方執行選項, 計劃動作},
    recipe::配方名片,
    工作場地,
};

// Share the CLI implementations, including its TTY and text fallback behavior.
#[path = "../../../../rime-cli/src/get_rime.rs"]
mod get_rime;
mod platform;
#[allow(dead_code)]
#[path = "../../../../rime-cli/src/ui.rs"]
mod ui;

struct CatalogSnapshot(Arc<rime_plum::配方名錄>);

impl mlua::UserData for CatalogSnapshot {}

fn catalog_snapshot(
    options: &Table,
    place: &工作場地,
    config: &工作區配置,
    settings: &處方執行選項,
) -> LuaResult<Arc<rime_plum::配方名錄>> {
    if let Some(handle) = options.get::<Option<mlua::AnyUserData>>("catalog")? {
        return Ok(handle.borrow::<CatalogSnapshot>()?.0.clone());
    }
    rime_plum::載入工作區名錄(config, Some(&place.工作區), &place.下載場地, settings)
        .map(Arc::new)
        .map_err(mlua::Error::external)
}

fn catalog_filters(options: &Table) -> LuaResult<Vec<String>> {
    match options.get::<Value>("filter")? {
        Value::Nil => Ok(Vec::new()),
        Value::String(text) => Ok(vec![text.to_str()?.to_string()]),
        Value::Table(seq) => seq.sequence_values::<String>().collect(),
        other => Err(mlua::Error::external(format!(
            "filter must be a string or string array, got {}",
            other.type_name()
        ))),
    }
}

/// 收集下載期間的進度事件, 操作結束後一次性回放給 Lua.
///
/// 上游回調要求 `Send + Sync`, 而 Lua 狀態不可跨線程共享, 因此不在下載線程
/// 直接調用 Lua; 改爲緩存事件, 由調用線程在返回前轉換爲 Lua 表.
///
/// `console` 爲真時, 同時把進度直接寫到 stderr, 供命令行在操作期間實時顯示.
/// 終端下以單行原地刷新, 非終端 (重定向/管道) 只輸出開始與完成行, 避免刷屏.
struct ProgressLog {
    events: Mutex<Vec<下載進度>>,
    console: bool,
    interactive: bool,
    width: usize,
    rendered: Mutex<usize>,
}

impl ProgressLog {
    fn new(console: bool) -> Self {
        Self {
            events: Mutex::new(Vec::new()),
            console,
            interactive: std::io::stderr().is_terminal(),
            width: terminal_width(),
            rendered: Mutex::new(0),
        }
    }

    fn print(&self, progress: &下載進度) {
        let stderr = std::io::stderr();
        let mut output = stderr.lock();
        if !self.interactive {
            match progress.階段 {
                下載階段::開始 => {
                    let _ = writeln!(output, "{} ...", short_label(&progress.標籤));
                }
                下載階段::完成 => {
                    let _ = writeln!(output, "{} 完成", short_label(&progress.標籤));
                }
                _ => {}
            }
            let _ = output.flush();
            return;
        }

        let line = truncate_line(&progress_line(progress), self.width.saturating_sub(1));
        let line_width = display_width(&line);
        let mut rendered = match self.rendered.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let padding = rendered.saturating_sub(line_width);
        let _ = write!(output, "\r{line}");
        for _ in 0..padding {
            let _ = output.write_all(b" ");
        }
        if progress.階段 == 下載階段::完成 {
            let _ = output.write_all(b"\n");
            *rendered = 0;
        } else {
            *rendered = line_width;
        }
        let _ = output.flush();
    }
}

fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|width| *width >= 20)
        .unwrap_or(80)
}

fn char_width(c: char) -> usize {
    let u = c as u32;
    let wide = (0x1100..=0x115f).contains(&u)
        || u == 0x2329
        || u == 0x232a
        || (0x2e80..=0xa4cf).contains(&u)
        || (0xac00..=0xd7a3).contains(&u)
        || (0xf900..=0xfaff).contains(&u)
        || (0xfe30..=0xfe4f).contains(&u)
        || (0xff00..=0xff60).contains(&u)
        || (0xffe0..=0xffe6).contains(&u)
        || (0x1f300..=0x1f64f).contains(&u)
        || (0x1f900..=0x1f9ff).contains(&u);
    if wide {
        2
    } else {
        1
    }
}

fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

fn truncate_line(text: &str, max: usize) -> String {
    if display_width(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let width = char_width(c);
        if used + width + 1 > max {
            break;
        }
        out.push(c);
        used += width;
    }
    out.push('…');
    out
}

/// 取操作標籤的精簡形式:
/// `正在克隆 https://host/owner/repo.git` → `正在克隆 owner/repo`.
fn short_label(label: &str) -> String {
    let mut parts = label.splitn(2, char::is_whitespace);
    let action = parts.next().unwrap_or(label);
    let Some(target) = parts.next() else {
        return label.to_string();
    };
    let target = target.trim();
    if target.is_empty() {
        return label.to_string();
    }
    let short = if target.contains("://") || target.starts_with("git@") {
        let segments: Vec<&str> = target
            .trim_end_matches('/')
            .split(['/', ':'])
            .filter(|segment| !segment.is_empty())
            .collect();
        let joined = match segments.as_slice() {
            [] => target.to_string(),
            [only] => (*only).to_string(),
            [.., owner, repo] => format!("{owner}/{repo}"),
        };
        joined.trim_end_matches(".git").to_string()
    } else {
        target.to_string()
    };
    if short.is_empty() {
        label.to_string()
    } else {
        format!("{action} {short}")
    }
}

/// 終端單行進度文本; 只保留階段與計數, 不拼接上游冗長的統計串.
fn progress_line(progress: &下載進度) -> String {
    let label = short_label(&progress.標籤);
    match progress.階段 {
        下載階段::開始 => format!("{label} ..."),
        下載階段::傳輸中 => {
            if progress.總數 > 0 {
                let percent = (100 * progress.當前)
                    .checked_div(progress.總數)
                    .unwrap_or(0);
                let kbytes = progress.已收字節 / 1024;
                format!(
                    "{label} {percent}% {}/{} ({kbytes} KiB)",
                    progress.當前, progress.總數
                )
            } else {
                format!("{label} {} B", progress.已收字節)
            }
        }
        下載階段::解算增量 => {
            format!("{label} 解算增量 {}/{}", progress.當前, progress.總數)
        }
        下載階段::檢出文件 => {
            if progress.總數 > 0 {
                format!("{label} 檢出 {}/{}", progress.當前, progress.總數)
            } else {
                format!("{label} 檢出")
            }
        }
        下載階段::完成 => format!("{label} 完成"),
    }
}

impl 下載進度回調 for ProgressLog {
    fn 回報(&self, progress: &下載進度) {
        if let Ok(mut events) = self.events.lock() {
            events.push(progress.clone());
        }
        if self.console {
            self.print(progress);
        }
    }
}

fn expand_path(value: String) -> PathBuf {
    rime_plum::展開家目錄(Path::new(&value))
}

fn option_path(options: &Table, name: &str) -> LuaResult<Option<PathBuf>> {
    options
        .get::<Option<String>>(name)
        .map(|value| value.map(expand_path))
}

fn option_bool(options: &Table, name: &str) -> LuaResult<bool> {
    options
        .get::<Option<bool>>(name)
        .map(|value| value.unwrap_or(false))
}

fn workspace(options: &Table) -> LuaResult<工作場地> {
    let root = option_path(options, "workspace")?.unwrap_or_else(rime_plum::默認工作區);
    let mut place = 工作場地::從工作區(root);
    if let Some(path) = option_path(options, "download_dir")? {
        place.下載場地 = path;
    }
    if let Some(path) = option_path(options, "source_dir")? {
        place.源碼場地 = path;
    }
    if let Some(path) = option_path(options, "staging_dir")? {
        place.整備場地 = path;
    }
    if let Some(path) = option_path(options, "target_dir")? {
        place.目標場地 = Some(path);
    }
    if let Some(frontend) = options.get::<Option<String>>("frontend")? {
        place.前端 = Some(frontend);
    }
    Ok(place)
}

fn place_and_config(options: &Table) -> LuaResult<(工作場地, 工作區配置)> {
    let mut place = workspace(options)?;
    let config = 工作區配置::從工作區載入(&place.工作區).map_err(mlua::Error::external)?;
    let profile: Option<String> = options.get("profile")?;
    if let Some(profile) = config
        .選取配置檔(profile.as_deref())
        .map_err(mlua::Error::external)?
    {
        place = profile.套用至(
            &place,
            &rime_plum::顯式場地標記 {
                工作區: options.contains_key("workspace")?,
                下載場地: options.contains_key("download_dir")?,
                源碼場地: options.contains_key("source_dir")?,
                整備場地: options.contains_key("staging_dir")?,
            },
        );
    }
    Ok((place, config))
}

fn options_settings(options: &Table, progress: Arc<ProgressLog>) -> LuaResult<處方執行選項> {
    let callback: Arc<dyn 下載進度回調> = progress;
    Ok(處方執行選項 {
        本地配方目錄: option_path(options, "local_dir")?,
        不下載: option_bool(options, "no_download")?,
        白跑: option_bool(options, "dry_run")?,
        下載參數: 下載參數 {
            host: options.get("host")?,
            proxy: options.get("proxy")?,
            token: options.get("token")?,
            ..Default::default()
        }
        .附帶進度回調(callback),
    })
}

struct Resolution {
    place: 工作場地,
    actions: Vec<計劃動作>,
    progress: Vec<下載進度>,
}

/// 展開配方計劃. `force_download` 用於 `download()`: 即使調用方傳入 dry_run,
/// 仍實際同步倉庫, 但只返回計劃而不執行安裝.
fn resolve(lua: &Lua, options: &Table, force_download: bool) -> LuaResult<Resolution> {
    let (place, config) = place_and_config(options)?;
    let progress = Arc::new(ProgressLog::new(option_bool(options, "progress")?));
    let mut settings = options_settings(options, progress.clone())?;
    if force_download {
        settings.白跑 = false;
    }
    let steps: Vec<處方步驟> = lua.from_value(options.get::<Value>("recipes")?)?;
    let catalog = catalog_snapshot(options, &place, &config, &settings)?;
    let actions = 展開處方計劃(
        &steps,
        &catalog,
        settings.本地配方目錄.as_deref(),
        &place.下載場地,
        &settings,
    )
    .map_err(mlua::Error::external)?;
    let progress = progress
        .events
        .lock()
        .map(|events| events.clone())
        .unwrap_or_default();
    Ok(Resolution {
        place,
        actions,
        progress,
    })
}

fn phase_name(phase: 下載階段) -> &'static str {
    match phase {
        下載階段::開始 => "start",
        下載階段::傳輸中 => "transfer",
        下載階段::解算增量 => "resolve",
        下載階段::檢出文件 => "checkout",
        下載階段::完成 => "done",
    }
}

fn progress_table(lua: &Lua, progress: &下載進度) -> LuaResult<Table> {
    let table = lua.create_table()?;
    table.set("phase", phase_name(progress.階段))?;
    table.set("label", progress.標籤.as_str())?;
    table.set("current", progress.當前)?;
    table.set("total", progress.總數)?;
    table.set("received_bytes", progress.已收字節)?;
    table.set("message", progress.訊息.as_str())?;
    Ok(table)
}

fn action_table(lua: &Lua, action: &計劃動作) -> LuaResult<Table> {
    let table = lua.create_table()?;
    match action {
        計劃動作::安裝配方 {
            來源, 安裝規則
        } => {
            table.set("kind", "install")?;
            table.set(
                "source_kind",
                match 來源 {
                    安裝源::配方名片(_) => "recipe",
                    安裝源::本地目錄(_) => "local",
                },
            )?;
            table.set("source", 來源.to_string())?;
            table.set("rules", lua.to_value(安裝規則)?)?;
        }
        計劃動作::加入方案(schemas) => {
            table.set("kind", "add")?;
            table.set(
                "schemas",
                lua.create_sequence_from(schemas.iter().map(String::as_str))?,
            )?;
        }
        計劃動作::配置補丁(patch) => {
            table.set("kind", "patch")?;
            table.set("config", patch.config.as_str())?;
            table.set("key", patch.key.as_str())?;
            table.set("value", patch.value.as_str())?;
        }
        計劃動作::選擇方案(schema) => {
            table.set("kind", "select")?;
            table.set("schema", schema.as_str())?;
        }
    }
    Ok(table)
}

fn actions_table(lua: &Lua, actions: &[計劃動作]) -> LuaResult<Table> {
    lua.create_sequence_from(
        actions
            .iter()
            .map(|action| action_table(lua, action))
            .collect::<LuaResult<Vec<_>>>()?,
    )
}

fn progress_events_table(lua: &Lua, progress: &[下載進度]) -> LuaResult<Table> {
    lua.create_sequence_from(
        progress
            .iter()
            .map(|event| progress_table(lua, event))
            .collect::<LuaResult<Vec<_>>>()?,
    )
}

fn is_engine_action(action: &計劃動作) -> bool {
    !matches!(action, 計劃動作::安裝配方 { .. })
}

fn perform_install(place: &工作場地, action: &計劃動作) -> LuaResult<usize> {
    match action {
        計劃動作::安裝配方 {
            來源, 安裝規則
        } => {
            let stats = match 來源 {
                安裝源::配方名片(recipe) => rime_plum::按規則安裝配方(
                    recipe,
                    &place.下載場地,
                    &place.源碼場地,
                    &place.整備場地,
                    安裝規則.as_ref(),
                ),
                安裝源::本地目錄(path) => rime_plum::從目錄安裝配方(
                    path,
                    &place.源碼場地,
                    &place.整備場地,
                    安裝規則.as_ref(),
                ),
            }
            .map_err(mlua::Error::external)?;
            Ok(stats.更新文件數)
        }
        _ => Ok(0),
    }
}

fn category_key(category: 配方分類) -> &'static str {
    match category {
        配方分類::配方集 => "set",
        配方分類::可定製配方 => "configurable",
        配方分類::配方包 => "package",
    }
}

fn pending_table(lua: &Lua, actions: &[&計劃動作]) -> LuaResult<Table> {
    let pending: Vec<計劃動作> = actions.iter().map(|action| (*action).clone()).collect();
    actions_table(lua, &pending)
}

fn build_module(lua: &Lua) -> LuaResult<Table> {
    let module = lua.create_table()?;
    platform::register(lua, &module)?;
    module.set("version", env!("CARGO_PKG_VERSION"))?;
    module.set(
        "parse_param_token",
        lua.create_function(|_, token: String| {
            Ok(rime_plum::manifest::解析參數賦值(&token)
                .map(|(key, value)| (Some(key.to_owned()), Some(value.to_owned())))
                .unwrap_or((None, None)))
        })?,
    )?;
    module.set(
        "parse_install_args",
        lua.create_function(|lua, (tokens, cwd): (Vec<String>, Option<String>)| {
            let cwd = match cwd {
                Some(path) => expand_path(path),
                None => std::env::current_dir().map_err(mlua::Error::external)?,
            };
            let steps = rime_plum::manifest::解析安裝參數(&tokens, Some(&cwd))
                .map_err(mlua::Error::external)?;
            lua.to_value(&steps)
        })?,
    )?;
    module.set(
        "select_recipes",
        lua.create_function(|lua, options: Table| {
            let (place, config) = place_and_config(&options)?;
            let progress = Arc::new(ProgressLog::new(option_bool(&options, "progress")?));
            let settings = options_settings(&options, progress)?;
            let catalog = catalog_snapshot(&options, &place, &config, &settings)?;
            let action = options
                .get::<Option<String>>("action")?
                .unwrap_or_else(|| "install".into());
            let recipes = ui::交互選擇配方(&catalog, &action, &catalog_filters(&options)?)
                .map_err(mlua::Error::external)?;
            let result = lua.create_table()?;
            result.set("recipes", lua.to_value(&recipes)?)?;
            result.set("catalog", lua.create_userdata(CatalogSnapshot(catalog))?)?;
            Ok(result)
        })?,
    )?;
    module.set(
        "get",
        lua.create_function(|_, options: Table| {
            if !cfg!(any(windows, target_os = "macos")) {
                return Err(mlua::Error::external(
                    "engine updates are supported only on Windows and macOS",
                ));
            }
            let version = options
                .get::<Option<String>>("version")?
                .unwrap_or_default();
            let settings = 下載參數 {
                host: options.get("host")?,
                proxy: options.get("proxy")?,
                token: options.get("token")?,
                ..Default::default()
            };
            // The shared updater contains unwraps; contain panics at the Lua boundary.
            std::thread::spawn(move || get_rime::更新引擎庫(&version, &settings))
                .join()
                .map_err(|_| mlua::Error::external("engine updater panicked"))?
                .map_err(mlua::Error::external)?;
            Ok(true)
        })?,
    )?;
    module.set(
        "init_logging",
        lua.create_function(|_, filter: Option<String>| {
            let filter = filter
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    std::env::var("RUST_LOG")
                        .ok()
                        .filter(|value| !value.is_empty())
                })
                .unwrap_or_else(|| "warn,rime=info,rime_plum=info".to_string());
            let mut builder = env_logger::Builder::new();
            builder.parse_filters(&filter);
            builder.format_timestamp(None).format_target(false);
            let _ = builder.try_init();
            Ok(())
        })?,
    )?;
    module.set(
        "default_workspace",
        lua.create_function(|_, ()| Ok(rime_plum::默認工作區().to_string_lossy().into_owned()))?,
    )?;
    module.set(
        "parse_recipe",
        lua.create_function(|lua, text: String| {
            let recipe: 配方名片 = text.parse().map_err(mlua::Error::external)?;
            let table = lua.create_table()?;
            table.set("owner", recipe.方家.as_str())?;
            table.set("name", recipe.名字.as_str())?;
            table.set("version", recipe.版本.clone())?;
            table.set("text", recipe.to_string())?;
            Ok(table)
        })?,
    )?;
    module.set(
        "resolve",
        lua.create_function(|lua, options: Table| {
            let resolution = resolve(lua, &options, false)?;
            let result = lua.create_table()?;
            result.set("actions", actions_table(lua, &resolution.actions)?)?;
            result.set(
                "progress",
                progress_events_table(lua, &resolution.progress)?,
            )?;
            Ok(result)
        })?,
    )?;
    module.set(
        "download",
        lua.create_function(|lua, options: Table| {
            let resolution = resolve(lua, &options, true)?;
            let result = lua.create_table()?;
            result.set("actions", actions_table(lua, &resolution.actions)?)?;
            result.set(
                "progress",
                progress_events_table(lua, &resolution.progress)?,
            )?;
            Ok(result)
        })?,
    )?;
    module.set(
        "install",
        lua.create_function(|lua, options: Table| {
            let dry_run = option_bool(&options, "dry_run")?;
            let defer = option_bool(&options, "defer_engine_actions")?;
            let resolution = resolve(lua, &options, false)?;
            let engine_actions: Vec<&計劃動作> = resolution
                .actions
                .iter()
                .filter(|action| is_engine_action(action))
                .collect();
            if !dry_run && !engine_actions.is_empty() && !defer {
                return Err(mlua::Error::external(format!(
                    "配方計劃包含 {} 個引擎動作 (add/patch/select), 本綁定不執行這些動作. \
                     請先呼叫 plum.resolve 並用 rimeapi 處理, 或傳入 defer_engine_actions=true 以僅安裝文件並取回 pending 動作.",
                    engine_actions.len()
                )));
            }
            let installed_recipes = resolution
                .actions
                .iter()
                .filter(|action| !is_engine_action(action))
                .count();
            if dry_run {
                let result = lua.create_table()?;
                result.set("updated_files", 0)?;
                result.set("installed_recipes", installed_recipes)?;
                result.set("actions", actions_table(lua, &resolution.actions)?)?;
                result.set(
                    "progress",
                    progress_events_table(lua, &resolution.progress)?,
                )?;
                result.set("pending", pending_table(lua, &engine_actions)?)?;
                return Ok(result);
            }
            let mut updated = 0usize;
            for action in &resolution.actions {
                updated += perform_install(&resolution.place, action)?;
            }
            let result = lua.create_table()?;
            result.set("updated_files", updated)?;
            result.set("installed_recipes", installed_recipes)?;
            result.set("actions", actions_table(lua, &resolution.actions)?)?;
            result.set(
                "progress",
                progress_events_table(lua, &resolution.progress)?,
            )?;
            if defer {
                result.set("pending", pending_table(lua, &engine_actions)?)?;
            } else {
                result.set("pending", lua.create_table()?)?;
            }
            Ok(result)
        })?,
    )?;
    module.set(
        "apply",
        lua.create_function(|lua, options: Table| {
            let dry_run = option_bool(&options, "dry_run")?;
            let handler: Option<mlua::Function> = options.get("on_engine_action")?;
            let resolution = resolve(lua, &options, false)?;
            let engine_actions: Vec<&計劃動作> = resolution
                .actions
                .iter()
                .filter(|action| is_engine_action(action))
                .collect();
            if !dry_run && !engine_actions.is_empty() && handler.is_none() {
                return Err(mlua::Error::external(format!(
                    "配方計劃包含 {} 個引擎動作 (add/patch/select), 請傳入 on_engine_action 回調以逐一執行.",
                    engine_actions.len()
                )));
            }
            let installed_recipes = resolution
                .actions
                .iter()
                .filter(|action| !is_engine_action(action))
                .count();
            if dry_run {
                let result = lua.create_table()?;
                result.set("updated_files", 0)?;
                result.set("installed_recipes", installed_recipes)?;
                result.set("executed_engine_actions", 0)?;
                result.set("executed_patches", 0)?;
                result.set("actions", actions_table(lua, &resolution.actions)?)?;
                result.set(
                    "progress",
                    progress_events_table(lua, &resolution.progress)?,
                )?;
                return Ok(result);
            }
            let mut updated = 0usize;
            let mut handled = 0usize;
            let mut patches = 0usize;
            for action in &resolution.actions {
                if is_engine_action(action) {
                    let handler = handler.as_ref().expect("已於前置檢查確認回調存在");
                    handler.call::<()>(action_table(lua, action)?)?;
                    handled += 1;
                    if matches!(action, 計劃動作::配置補丁(_)) {
                        patches += 1;
                    }
                } else {
                    updated += perform_install(&resolution.place, action)?;
                }
            }
            let result = lua.create_table()?;
            result.set("updated_files", updated)?;
            result.set("installed_recipes", installed_recipes)?;
            result.set("executed_engine_actions", handled)?;
            result.set("executed_patches", patches)?;
            result.set("actions", actions_table(lua, &resolution.actions)?)?;
            result.set(
                "progress",
                progress_events_table(lua, &resolution.progress)?,
            )?;
            Ok(result)
        })?,
    )?;
    module.set(
        "catalog",
        lua.create_function(|lua, options: Table| {
            let (place, config) = place_and_config(&options)?;
            let progress = Arc::new(ProgressLog::new(option_bool(&options, "progress")?));
            let settings = options_settings(&options, progress.clone())?;
            let catalog = catalog_snapshot(&options, &place, &config, &settings)?;
            let filters = catalog_filters(&options)?;
            let candidates = 整理名錄條目(&catalog, &filters).map_err(mlua::Error::external)?;
            let entries = lua.create_table()?;
            for candidate in candidates {
                let entry = lua.create_table()?;
                entry.set("id", candidate.標識.as_str())?;
                entry.set("reference", candidate.調用引用.as_str())?;
                entry.set("category", category_key(candidate.分類))?;
                entry.set("category_name", candidate.分類.標題())?;
                entry.set("name", candidate.中文名())?;
                entry.set("summary", candidate.簡短摘要())?;
                entry.set("description", candidate.條目.description.as_deref())?;
                entry.set("source", candidate.條目.source.as_deref())?;
                entry.set("dependencies", lua.to_value(&candidate.條目.dependencies)?)?;
                entry.set("params", lua.to_value(&candidate.預填參數)?)?;
                entry.set(
                    "param_order",
                    lua.create_sequence_from(candidate.條目.params.keys().map(String::as_str))?,
                )?;
                let param_defs = lua.create_table()?;
                for (key, def) in &candidate.條目.params {
                    let definition = lua.create_table()?;
                    definition.set("required", def.required)?;
                    definition.set("default", def.default.as_deref())?;
                    definition.set(
                        "values",
                        lua.create_sequence_from(def.values.iter().map(String::as_str))?,
                    )?;
                    definition.set("description", def.description.as_deref())?;
                    param_defs.set(key.as_str(), definition)?;
                }
                entry.set("param_defs", param_defs)?;
                entry.set("pending_params", candidate.仍有待填參數())?;
                entries.push(entry)?;
            }
            let result = lua.create_table()?;
            result.set("entries", entries)?;
            result.set("handle", lua.create_userdata(CatalogSnapshot(catalog))?)?;
            result.set(
                "progress",
                progress_events_table(
                    lua,
                    &progress
                        .events
                        .lock()
                        .map(|events| events.clone())
                        .unwrap_or_default(),
                )?,
            )?;
            Ok(result)
        })?,
    )?;
    module.set(
        "paths",
        lua.create_function(|lua, options: Table| {
            let (place, _) = place_and_config(&options)?;
            let result = lua.create_table()?;
            result.set("workspace", place.工作區.to_string_lossy().into_owned())?;
            result.set(
                "download_dir",
                place.下載場地.to_string_lossy().into_owned(),
            )?;
            result.set("source_dir", place.源碼場地.to_string_lossy().into_owned())?;
            result.set("staging_dir", place.整備場地.to_string_lossy().into_owned())?;
            result.set(
                "target_dir",
                place
                    .目標場地
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned()),
            )?;
            Ok(result)
        })?,
    )?;
    module.set(
        "workspace",
        lua.create_function(|lua, options: Table| {
            let (place, _) = place_and_config(&options)?;
            let (target, frontend) = place.解析部署目標().map_err(mlua::Error::external)?;
            let detected = rime_plum::探測全部前端();
            let result = lua.create_table()?;
            result.set("workspace", place.工作區.to_string_lossy().into_owned())?;
            result.set(
                "download_dir",
                place.下載場地.to_string_lossy().into_owned(),
            )?;
            result.set("source_dir", place.源碼場地.to_string_lossy().into_owned())?;
            result.set("staging_dir", place.整備場地.to_string_lossy().into_owned())?;
            result.set("target_dir", target.to_string_lossy().into_owned())?;
            result.set("frontend", frontend.map(|f| f.規範名稱()))?;
            let frontends = lua.create_table()?;
            for info in detected {
                let entry = lua.create_table()?;
                entry.set("type", info.類型.規範名稱())?;
                entry.set("user_dir", info.用戶目錄.to_string_lossy().into_owned())?;
                frontends.push(entry)?;
            }
            result.set("frontends", frontends)?;
            Ok(result)
        })?,
    )?;
    module.set(
        "new_recipe",
        lua.create_function(|lua, options: Table| {
            let cwd = match option_path(&options, "cwd")? {
                Some(path) => path,
                None => std::env::current_dir().map_err(mlua::Error::external)?,
            };
            let name: Option<String> = options.get("name")?;
            let result = 創建配方模板(&cwd, name.as_deref()).map_err(mlua::Error::external)?;
            let table = lua.create_table()?;
            table.set("path", result.文件路徑.to_string_lossy().into_owned())?;
            table.set("template_type", result.模板類型.to_string())?;
            table.set(
                "schemas",
                lua.create_sequence_from(result.探測方案.iter().map(String::as_str))?,
            )?;
            Ok(table)
        })?,
    )?;
    module.set(
        "target",
        lua.create_function(|lua, options: Table| {
            let (place, _) = place_and_config(&options)?;
            let (target, frontend) = place.解析部署目標().map_err(mlua::Error::external)?;
            let result = lua.create_table()?;
            result.set("path", target.to_string_lossy().into_owned())?;
            result.set("frontend", frontend.map(|f| f.規範名稱()))?;
            Ok(result)
        })?,
    )?;
    module.set(
        "deploy",
        lua.create_function(|lua, options: Table| {
            let (place, _) = place_and_config(&options)?;
            let (target, frontend) = place.解析部署目標().map_err(mlua::Error::external)?;
            部署輸入法固件(&place.整備場地, &target).map_err(mlua::Error::external)?;
            let result = lua.create_table()?;
            result.set("staging", place.整備場地.to_string_lossy().into_owned())?;
            result.set("target", target.to_string_lossy().into_owned())?;
            result.set("frontend", frontend.map(|f| f.規範名稱()))?;
            Ok(result)
        })?,
    )?;
    let capabilities = lua.create_table()?;
    capabilities.set("recipe_management", true)?;
    capabilities.set("download", true)?;
    capabilities.set("install", true)?;
    capabilities.set("deploy", true)?;
    capabilities.set("embedded_engine", false)?;
    capabilities.set("catalog_snapshot", true)?;
    capabilities.set("interactive_selection", true)?;
    capabilities.set("filesystem", true)?;
    capabilities.set("parameter_tokens", true)?;
    capabilities.set("get", cfg!(any(windows, target_os = "macos")))?;
    module.set("capabilities", capabilities)?;
    Ok(module)
}

#[cfg(feature = "luajit")]
#[mlua::lua_module]
fn rimeplum_luajit(lua: &Lua) -> LuaResult<Table> {
    build_module(lua)
}

#[cfg(not(feature = "luajit"))]
#[mlua::lua_module]
fn rimeplum_lua(lua: &Lua) -> LuaResult<Table> {
    build_module(lua)
}
