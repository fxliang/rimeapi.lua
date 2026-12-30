// Unit tests for setup state without opening a real terminal.
use super::*;
use crossterm::event::KeyEvent;
use tempfile::TempDir;

fn options() -> AiOptions {
    AiOptions {
        base_url: "https://api.example/v1".into(),
        model: None,
        api_key_env: "TEST_KEY".into(),
        skills: vec![],
        session_key: None,
        user_agent: None,
        api: None,
    }
}

#[test]
fn api_selection_is_persisted_and_explicit_overrides_win() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    let mut form = Form::new(options(), true);
    assert_eq!(form.options().unwrap().api, Some(ai::Api::ChatCompletions));
    form.focus = API;
    form.event(key(KeyCode::Enter)).unwrap();
    assert_eq!(form.options().unwrap().api, Some(ai::Api::Responses));
    let prefs = Preferences {
        api: form.options().unwrap().api,
        ..Default::default()
    };
    prefs.save(&path).unwrap();
    let prefs = Preferences::load(&path).unwrap();
    let mut current = options();
    prefs.merge_ai(&mut current, false, false);
    assert_eq!(current.api, Some(ai::Api::Responses));
    current.api = Some(ai::Api::ChatCompletions);
    prefs.merge_ai(&mut current, false, false);
    assert_eq!(current.api, Some(ai::Api::ChatCompletions));
    form.event(key(KeyCode::Enter)).unwrap();
    assert_eq!(form.options().unwrap().api, Some(ai::Api::ChatCompletions));
    form.values[API] = "invalid".into();
    assert!(form.options().is_err());
}

#[test]
fn user_agent_settings_roundtrip_override_clear_and_validation() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    let prefs = Preferences {
        user_agent: Some("opencode".into()),
        ..Default::default()
    };
    prefs.save(&path).unwrap();
    let prefs = Preferences::load(&path).unwrap();
    let mut current = options();
    prefs.merge_ai(&mut current, false, false);
    assert_eq!(current.user_agent.as_deref(), Some("opencode"));
    current.user_agent = Some("codex".into());
    prefs.merge_ai(&mut current, false, false);
    assert_eq!(current.user_agent.as_deref(), Some("codex"));
    current.user_agent = Some(String::new());
    prefs.merge_ai(&mut current, false, false);
    assert_eq!(current.user_agent.as_deref(), Some(""));

    let mut form = Form::new(options(), true);
    assert!(form.fields().contains(&USER_AGENT));
    form.focus = USER_AGENT;
    form.event(Event::Paste("pi".into())).unwrap();
    assert_eq!(form.options().unwrap().user_agent.as_deref(), Some("pi"));
    form.values[USER_AGENT].clear();
    assert!(form.options().unwrap().user_agent.is_none());
    form.values[USER_AGENT] = "bad\r\nInjected: header".into();
    assert!(form.options().is_err());
    let prefs = Preferences {
        user_agent: Some(form.values[USER_AGENT].clone()),
        ..Default::default()
    };
    assert!(prefs.save(&path).is_err());
}

fn key(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

#[test]
fn key_is_overridden_only_after_edit_and_escape_rolls_back() {
    let mut form = Form::new(options(), true);
    form.focus = KEY;
    form.event(key(KeyCode::Enter)).unwrap();
    form.event(Event::Paste("secret".into())).unwrap();
    assert_eq!(
        form.options().unwrap().session_key.as_deref(),
        Some("secret")
    );
    form.event(key(KeyCode::Esc)).unwrap();
    assert!(form.options().unwrap().session_key.is_none());
    form.event(key(KeyCode::Enter)).unwrap();
    form.event(Event::Key(KeyEvent::new(
        KeyCode::Char('u'),
        KeyModifiers::CONTROL,
    )))
    .unwrap();
    form.event(key(KeyCode::Enter)).unwrap();
    assert_eq!(form.options().unwrap().session_key.as_deref(), Some(""));
}

#[test]
fn new_and_open_modes_select_only_relevant_fields() {
    let mut form = Form::new(options(), false);
    assert!(form.fields().contains(&USER));
    assert!(!form.fields().contains(&WORKSPACE));
    form.set_mode(false).unwrap();
    assert!(!form.fields().contains(&USER));
    form.next(1);
    assert_eq!(form.focus, WORKSPACE);
    form.next(1);
    assert_eq!(form.focus, CONTINUE);
}

#[test]
fn tools_are_hidden_when_detected_and_new_tasks_stay_in_hidden_directory() {
    let temp = TempDir::new().unwrap();
    fs::write(temp.path().join("schema_tester.lua"), "").unwrap();
    let mut form = Form::new(options(), false);
    form.values[RUNTIME] = display_path(temp.path());
    assert!(!form.fields().contains(&RUNTIME));
    form.new = false;
    form.values[WORKSPACE] = display_path(temp.path());
    form.set_mode(true).unwrap();
    assert!(expanded(&form.values[WORKSPACE])
        .starts_with(preferences::workspaces_dir().unwrap()));
}

#[test]
fn directory_picker_supports_enter_selection_and_plain_paste() {
    let temp = TempDir::new().unwrap();
    let child = temp.path().join("child");
    fs::create_dir(&child).unwrap();
    // Navigation canonicalizes paths (including Windows verbatim prefixes and
    // macOS temporary-directory aliases); compare against the same form.
    let child = child.canonicalize().unwrap();
    let parent = temp.path().canonicalize().unwrap();
    let mut picker = Picker::directory(temp.path()).unwrap();
    picker.event(Event::Paste("child".into())).unwrap();
    picker.event(key(KeyCode::Enter)).unwrap();
    assert_eq!(picker.path, child);
    picker.navigate(child.join(".."));
    assert_eq!(picker.path, parent);
    picker.navigate(child.clone());
    assert!(
        matches!(picker.event(key(KeyCode::Enter)).unwrap(), PickAction::Selected(p) if Path::new(&p) == child)
    );
}

#[test]
fn displayed_paths_are_short_but_keep_the_tail() {
    let path = Path::new("/very/long/路径/hidden/workspace");
    let shown = ui::short_path(path, 16);
    assert!(shown.chars().count() <= 16);
    assert!(shown.starts_with('…'));
    assert!(shown.ends_with("workspace"));
}

#[test]
fn directory_settings_always_expose_both_sources() {
    let mut form = Form::new(options(), false);
    form.directories = true;
    for new in [true, false] {
        form.new = new;
        assert_eq!(form.fields(), vec![USER, SHARED, CONTINUE]);
    }
}

#[test]
fn resource_dialog_only_asks_for_sources() {
    let mut form = Form::new(options(), false);
    form.values[RUNTIME] = display_path(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .as_path(),
    );
    assert_eq!(form.fields(), vec![MODE, USER, SHARED, CONTINUE]);
}

#[test]
fn selecting_a_parent_preserves_new_workspace_name() {
    let temp = TempDir::new().unwrap();
    let mut form = Form::new(options(), false);
    form.values[WORKSPACE] = display_path(&temp.path().join("new task"));
    form.focus = WORKSPACE;
    form.event(key(KeyCode::Enter)).unwrap();
    assert!(form.picker.is_some());
    form.event(key(KeyCode::Char(' '))).unwrap();
    assert_eq!(
        expanded(&form.values[WORKSPACE]),
        temp.path().join("new task")
    );
}

#[test]
fn saved_preferences_cannot_contain_the_session_key() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("settings.json");
    let mut opt = options();
    opt.session_key = Some("must-not-persist".into());
    let prefs = Preferences {
        base_url: Some(opt.base_url.clone()),
        model: Some("model".into()),
        api_key: Some("must-not-persist".into()),
        ..Default::default()
    };
    prefs.save(&path).unwrap();
    assert!(fs::read_to_string(&path)
        .unwrap()
        .contains("must-not-persist"));
    let loaded = Preferences::load(&path).unwrap();
    loaded.merge_ai(&mut opt, false, false);
    assert_eq!(opt.model.as_deref(), Some("model"));
    assert_eq!(opt.session_key.as_deref(), Some("must-not-persist"));
    opt.base_url = "https://explicit.example/v1".into();
    opt.model = Some("explicit".into());
    loaded.merge_ai(&mut opt, true, true);
    assert_eq!(opt.model.as_deref(), Some("explicit"));
    assert_eq!(opt.base_url, "https://explicit.example/v1");
    assert!(
        opt.session_key.is_none(),
        "an unrelated explicit URL must not inherit a saved key"
    );
    fs::write(path, r#"{"key":"unexpected-secret-field"}"#).unwrap();
    assert!(Preferences::load(&temp.path().join("settings.json")).is_err());
}

#[test]
fn credentials_in_api_urls_are_not_persisted() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("settings.json");
    for base in [
        "https://user:secret@example.com/v1",
        "https://example.com/v1?key=secret",
        "http://remote.example/v1",
    ] {
        assert!(Preferences {
            base_url: Some(base.into()),
            ..Default::default()
        }
        .save(&path)
        .is_err());
        assert!(!path.exists());
    }
}

#[test]
fn continue_and_save_work_without_function_keys() {
    for api_only in [false, true] {
        let mut form = Form::new(options(), api_only);
        form.focus = CONTINUE;
        assert!(form.event(key(KeyCode::Enter)).unwrap());
        form.focus = if api_only { BASE } else { USER };
        form.edit();
        assert!(form
            .event(Event::Key(KeyEvent::new(
                KeyCode::Char('s'),
                KeyModifiers::CONTROL
            )))
            .unwrap());
        assert!(form.editing.is_none());
    }
    assert!(!crate::ui::submit_key(&KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::NONE
    )));
}
