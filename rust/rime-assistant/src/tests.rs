use super::*;
use crate::{
    proposal::{Edit, Proposal},
    testing::{Assertion, Case, Suite},
    workspace::{hash, relative, write_json},
};
use std::{collections::BTreeMap, fs};
use tempfile::TempDir;

fn fixture() -> (TempDir, Workspace) {
    let dir = TempDir::new().unwrap();
    fs::create_dir(dir.path().join("user")).unwrap();
    fs::create_dir(dir.path().join("shared")).unwrap();
    fs::create_dir(dir.path().join("user/build")).unwrap();
    fs::write(dir.path().join("user/build/stale.yaml"), "stale").unwrap();
    fs::write(dir.path().join("user/test.custom.yaml"), "patch: {}\n").unwrap();
    fs::write(
        dir.path().join("shared/test.schema.yaml"),
        "schema:\n  schema_id: test\n",
    )
    .unwrap();
    let ws = Workspace::init(
        &dir.path().join("sandbox"),
        &dir.path().join("user"),
        &dir.path().join("shared"),
    )
    .unwrap();
    (dir, ws)
}

fn suite() -> Suite {
    Suite {
        schema_id: "test".into(),
        cases: vec![Case {
            name: "normal input".into(),
            send: "a".into(),
            options: BTreeMap::new(),
            assertions: vec![Assertion::Candidate {
                index: 1,
                text: "啊".into(),
            }],
        }],
    }
}

fn proposal(ws: &Workspace) -> Proposal {
    Proposal {
        revision: ws.revision().unwrap(),
        summary: "test".into(),
        edits: vec![Edit {
            path: "user/test.custom.yaml".into(),
            expected_sha256: Some(hash(b"patch: {}\n")),
            content: "patch:\n  menu/page_size: 9\n".into(),
        }],
        suite: suite(),
    }
}

#[test]
fn workspace_can_import_resources_without_binding_a_scheme() {
    let dir = TempDir::new().unwrap();
    let user = dir.path().join("user");
    let shared = dir.path().join("shared");
    fs::create_dir(&user).unwrap();
    fs::create_dir(&shared).unwrap();
    fs::write(user.join("default.custom.yaml"), "patch: {}\n").unwrap();
    let root = dir.path().join("workspace");
    let ws = Workspace::init(&root, &user, &shared).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("workspace.json")).unwrap()).unwrap();
    assert!(manifest.get("schema").is_none());
    assert!(ws.root.join("work/user/default.custom.yaml").is_file());
    assert!(ws.diff().unwrap().is_empty());
    suite().validate().unwrap();
    let mut invalid = suite();
    for id in ["", "../bad", "bad/id"] {
        invalid.schema_id = id.into();
        assert!(invalid.validate().is_err());
    }
    let mut another = suite();
    another.schema_id = "another_scheme".into();
    another.validate().unwrap();
    let mut p = proposal(&ws);
    p.edits.clear();
    p.suite = another;
    p.validate(&ws).unwrap();
    drop(ws);
    Workspace::open(&root).unwrap();
}

#[test]
fn cache_cleanup_preserves_drafts_and_reports() {
    let (_dir, ws) = fixture();
    let before = ws.revision().unwrap();
    fs::create_dir_all(ws.root.join("runs/old/user/build")).unwrap();
    fs::write(ws.root.join("runs/old/user/build/cache"), "cache").unwrap();
    fs::create_dir(ws.root.join("reports")).unwrap();
    for name in [
        "request.txt",
        "proposal.json",
        "suite.json",
        "reports/latest.json",
    ] {
        fs::write(ws.root.join(name), "keep").unwrap();
    }
    assert!(ws.clear_cache().unwrap().contains("cleared"));
    assert!(!ws.root.join("runs").exists());
    assert_eq!(before, ws.revision().unwrap());
    for name in [
        "request.txt",
        "proposal.json",
        "suite.json",
        "reports/latest.json",
    ] {
        assert_eq!(fs::read_to_string(ws.root.join(name)).unwrap(), "keep");
    }
    assert!(ws.clear_cache().unwrap().contains("No test cache"));
}

#[cfg(unix)]
#[test]
fn cache_cleanup_rejects_symlink_escape() {
    let (dir, ws) = fixture();
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "keep").unwrap();
    std::os::unix::fs::symlink(&outside, ws.root.join("runs")).unwrap();
    assert!(ws.clear_cache().is_err());
    assert!(outside.join("keep").is_file());
}

#[test]
fn history_cleanup_removes_only_conversation_checkpoints_and_runs() {
    let (dir, ws) = fixture();
    proposal(&ws).apply(&ws).unwrap();
    crate::checkpoints::capture(&ws).unwrap();
    let before = ws.revision().unwrap();
    fs::create_dir_all(ws.root.join("runs/old/user/build")).unwrap();
    fs::write(ws.root.join("runs/old/user/build/cache"), "cache").unwrap();
    fs::create_dir(ws.root.join("reports")).unwrap();
    let kept = [
        "request.txt",
        "proposal.json",
        "suite.json",
        "reports/latest.json",
        "reports/baseline.json",
        "writeback.json",
        "last-restore.json",
    ];
    for name in kept {
        fs::write(ws.root.join(name), "keep").unwrap();
    }
    fs::write(ws.root.join("conversation.json"), "old conversation").unwrap();
    for _ in 0..2 {
        ws.clear_history().unwrap();
        assert!(!ws.root.join("runs").exists());
        assert!(!ws.root.join("checkpoints").exists());
        assert_eq!(
            fs::read_to_string(ws.root.join("conversation.json")).unwrap(),
            "[]"
        );
        assert_eq!(before, ws.revision().unwrap());
        for name in kept {
            assert_eq!(fs::read_to_string(ws.root.join(name)).unwrap(), "keep");
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("user/test.custom.yaml")).unwrap(),
            "patch: {}\n"
        );
    }
}

#[cfg(unix)]
#[test]
fn history_cleanup_rejects_links_and_invalid_targets_before_deleting() {
    for target in ["runs", "checkpoints", "conversation.json"] {
        let (dir, ws) = fixture();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), "keep").unwrap();
        fs::create_dir(ws.root.join("runs")).unwrap();
        fs::write(ws.root.join("runs/keep"), "cache").unwrap();
        let path = ws.root.join(target);
        if target == "runs" {
            fs::remove_dir_all(&path).unwrap();
        }
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(ws.clear_history().is_err());
        assert_eq!(fs::read_to_string(outside.join("keep")).unwrap(), "keep");
        if target != "runs" {
            assert!(ws.root.join("runs/keep").exists());
        }
    }
    let (_dir, ws) = fixture();
    fs::create_dir(ws.root.join("runs")).unwrap();
    fs::write(ws.root.join("runs/keep"), "cache").unwrap();
    fs::write(ws.root.join("checkpoints"), "not a directory").unwrap();
    assert!(ws.clear_history().is_err());
    assert!(ws.root.join("runs/keep").exists());
}

#[test]
fn paths_are_portably_confined() {
    for p in [
        "",
        "../foo",
        "/foo",
        "a/../b",
        "a//b",
        "a/./b",
        "C:/foo",
        "a\\b",
        "a\0b",
        "user/NUL",
        "user/COM1.yaml",
        "user/aux.txt",
        "a/ending.",
        "a/space ",
        "a/line\nbreak",
    ] {
        assert!(relative(p).is_err(), "{p:?}");
    }
    assert!(relative("user/中文.custom.yaml").is_ok());
}

#[test]
fn snapshot_is_filtered_and_does_not_touch_sources() {
    let (dir, ws) = fixture();
    assert!(!ws.root.join("baseline/user/build").exists());
    proposal(&ws).apply(&ws).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("user/test.custom.yaml")).unwrap(),
        "patch: {}\n"
    );
    assert!(ws.diff().unwrap().contains("menu/page_size"));
}

#[test]
fn stale_proposals_and_unread_changes_are_rejected() {
    let (_dir, ws) = fixture();
    let p = proposal(&ws);
    fs::write(
        ws.root.join("work/user/test.custom.yaml"),
        "external change",
    )
    .unwrap();
    assert!(p.apply(&ws).is_err());
    let mut p = proposal(&ws);
    p.revision = ws.revision().unwrap();
    assert!(p.validate(&ws).is_err());
}

#[test]
fn proposal_rejects_traversal_shared_duplicate_and_missing_hash() {
    let (_dir, ws) = fixture();
    for path in [
        "../escape",
        "user/../../escape",
        "shared/test.schema.yaml",
        "user/build/a.yaml",
    ] {
        let mut p = proposal(&ws);
        p.edits[0].path = path.into();
        assert!(p.validate(&ws).is_err());
    }
    let mut p = proposal(&ws);
    p.edits[0].expected_sha256 = None;
    assert!(p.validate(&ws).is_err());
    let mut p = proposal(&ws);
    p.edits.push(Edit {
        path: "user/test.custom.yaml".into(),
        expected_sha256: Some(hash(b"patch: {}\n")),
        content: "x".into(),
    });
    assert!(p.validate(&ws).is_err());
}

#[test]
fn baseline_and_shared_are_immutable() {
    let (_dir, ws) = fixture();
    fs::write(ws.root.join("work/shared/test.schema.yaml"), "oops").unwrap();
    assert!(ws.revision().is_err());
    let (_dir, ws) = fixture();
    fs::write(ws.root.join("baseline/user/test.custom.yaml"), "oops").unwrap();
    assert!(ws.revision().is_err());
}

#[test]
fn workspace_lock_and_resume() {
    let (_dir, ws) = fixture();
    let path = ws.root.clone();
    assert!(Workspace::open(&path).is_err());
    drop(ws);
    Workspace::open(&path).unwrap();
}

#[test]
fn nonempty_typed_assertions_required() {
    let mut s = suite();
    s.cases.clear();
    assert!(s.validate().is_err());
    let mut s = suite();
    s.cases[0].assertions.clear();
    assert!(s.validate().is_err());
    let mut s = suite();
    s.cases[0].assertions = vec![Assertion::Candidate {
        index: 0,
        text: "x".into(),
    }];
    assert!(s.validate().is_err());
    assert!(serde_json::from_str::<Suite>(
        r#"{"schema_id":"test","cases":[],"lua":"os.execute('bad')"}"#
    )
    .is_err());
    assert_eq!(
        testing::lua_string("'\n啊"),
        "\"\\039\\010\\229\\149\\138\""
    );
}

#[test]
fn exports_require_current_passing_suite_and_revision() {
    let (dir, ws) = fixture();
    assert!(ws.export(&dir.path().join("out")).is_err());
    write_json(&ws.root.join("suite.json"), &suite()).unwrap();
    fs::create_dir(ws.root.join("reports")).unwrap();
    let report = testing::Report {
        revision: ws.revision().unwrap(),
        suite_sha256: hash(&serde_json::to_vec(&suite()).unwrap()),
        baseline: false,
        passed: true,
        exit_code: Some(0),
        timed_out: false,
        cases: 1,
        run: "test".into(),
        runtime: "test".into(),
        lua: "test".into(),
    };
    write_json(&ws.root.join("reports/latest.json"), &report).unwrap();
    ws.export(&dir.path().join("out")).unwrap();
    assert!(Workspace::open(&dir.path().join("out")).is_ok());
    let mut s = suite();
    s.cases[0].send = "b".into();
    write_json(&ws.root.join("suite.json"), &s).unwrap();
    assert!(testing::require_pass(&ws).is_err());
    write_json(&ws.root.join("suite.json"), &suite()).unwrap();
    fs::write(ws.root.join("work/user/new.yaml"), "changed").unwrap();
    assert!(testing::require_pass(&ws).is_err());
}

#[cfg(unix)]
#[test]
fn symlink_sources_and_later_link_injection_rejected() {
    use std::os::unix::fs::symlink;
    let (dir, ws) = fixture();
    symlink(
        dir.path().join("user/test.custom.yaml"),
        ws.root.join("work/user/link.yaml"),
    )
    .unwrap();
    assert!(ws.revision().is_err());
    symlink(
        dir.path().join("user/test.custom.yaml"),
        dir.path().join("shared/link.yaml"),
    )
    .unwrap();
    assert!(Workspace::init(
        &dir.path().join("another"),
        &dir.path().join("user"),
        &dir.path().join("shared"),
    )
    .is_err());
}

#[test]
fn live_writeback_uses_accepted_copy_not_stale_or_missing_proposal() {
    let (dir, ws) = fixture();
    let p = proposal(&ws);
    write_json(&ws.root.join("proposal.json"), &p).unwrap();
    p.apply(&ws).unwrap();
    assert!(
        p.preview(&ws).is_err(),
        "applying makes the original proposal stale"
    );
    assert!(
        ws.preview_apply_to_user().is_err(),
        "tests must pass before write-back"
    );
    let report = testing::Report {
        revision: ws.revision().unwrap(),
        suite_sha256: hash(&serde_json::to_vec(&p.suite).unwrap()),
        baseline: false,
        passed: true,
        exit_code: Some(0),
        timed_out: false,
        cases: 1,
        run: "test fixture".into(),
        runtime: "test".into(),
        lua: "test".into(),
    };
    fs::create_dir(ws.root.join("reports")).unwrap();
    write_json(&ws.root.join("reports/latest.json"), &report).unwrap();
    let preview = ws.preview_apply_to_user().unwrap();
    assert!(preview.text.contains("NOT written yet"));
    let live_user = dir.path().join("user").canonicalize().unwrap();
    assert!(preview.text.contains(&crate::ui::display_path(&live_user)));
    assert!(!preview.text.contains(r"\\?\"));
    assert!(preview
        .text
        .contains(&crate::ui::display_path(&ws.root.join("work/user"))));
    assert!(preview.text.contains("+  menu/page_size: 9"));
    assert_eq!(
        fs::read_to_string(dir.path().join("user/test.custom.yaml")).unwrap(),
        "patch: {}\n"
    );
    fs::remove_file(ws.root.join("proposal.json")).unwrap();
    ws.preview_apply_to_user().unwrap();
    let result = ws.apply_to_user(&preview).unwrap();
    assert!(result.contains("Applied 1 changed file(s) to live user directory"));
    assert!(result.contains(&crate::ui::display_path(&live_user)));
    assert!(!result.contains(r"\\?\"));
    // Display normalization never changes the real canonical target or manifest.
    assert_eq!(ws.manifest.source_user, live_user);
    assert_eq!(
        fs::read_to_string(dir.path().join("user/test.custom.yaml")).unwrap(),
        p.edits[0].content
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("shared/test.schema.yaml")).unwrap(),
        "schema:\n  schema_id: test\n"
    );
    fs::write(
        ws.root.join("work/user/extra.yaml"),
        "changed after acceptance",
    )
    .unwrap();
    assert!(ws.preview_apply_to_user().is_err());
    assert!(ws.apply_to_user(&preview).is_err());
    assert!(!dir.path().join("user/extra.yaml").exists());
}

// Synthetic acceptance is limited to disposable write-back fixtures; no Rime
// behavior is asserted here.
fn accept_writeback_fixture(ws: &Workspace) {
    let suite: Suite =
        serde_json::from_slice(&fs::read(ws.root.join("suite.json")).unwrap()).unwrap();
    let report = testing::Report {
        revision: ws.revision().unwrap(),
        suite_sha256: hash(&serde_json::to_vec(&suite).unwrap()),
        baseline: false,
        passed: true,
        exit_code: Some(0),
        timed_out: false,
        cases: suite.cases.len(),
        run: "synthetic writeback fixture".into(),
        runtime: "fixture".into(),
        lua: "not executed".into(),
    };
    fs::create_dir_all(ws.root.join("reports")).unwrap();
    write_json(&ws.root.join("reports/latest.json"), &report).unwrap();
}

#[test]
fn rewind_after_writeback_restores_live_even_with_zero_baseline_diff() {
    let (dir, ws) = fixture();
    write_json(&ws.root.join("suite.json"), &suite()).unwrap();
    let checkpoint = checkpoints::capture(&ws).unwrap();
    let mut p = proposal(&ws);
    p.edits.push(Edit {
        path: "user/added.custom.yaml".into(),
        expected_sha256: None,
        content: "patch: {}\n".into(),
    });
    p.apply(&ws).unwrap();
    accept_writeback_fixture(&ws);
    ws.apply_to_user(&ws.preview_apply_to_user().unwrap())
        .unwrap();
    assert!(dir.path().join("user/added.custom.yaml").exists());
    fs::write(dir.path().join("user/untracked.yaml"), "keep me\n").unwrap();

    checkpoints::restore(&ws, &checkpoint).unwrap();
    assert!(ws.diff().unwrap().is_empty());
    assert!(
        ws.preview_apply_to_user().is_err(),
        "rewind invalidates acceptance"
    );
    assert!(ws
        .live_status()
        .unwrap()
        .contains("2 tracked user files differ"));
    assert!(ws
        .read_live_user("test.custom.yaml", 1024)
        .unwrap()
        .contains("page_size: 9"));
    assert!(ws.read_live_user("untracked.yaml", 1024).is_err());
    accept_writeback_fixture(&ws);
    let preview = ws.preview_apply_to_user().unwrap();
    assert!(preview.text.contains("-  menu/page_size: 9"));
    assert!(preview.text.contains("added.custom.yaml"));
    ws.apply_to_user(&preview).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("user/test.custom.yaml")).unwrap(),
        "patch: {}\n"
    );
    assert!(!dir.path().join("user/added.custom.yaml").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("user/untracked.yaml")).unwrap(),
        "keep me\n"
    );
    assert!(ws
        .live_status()
        .unwrap()
        .contains("0 tracked user files differ"));
    assert!(ws.preview_apply_to_user().is_err(), "already synchronized");
}

#[test]
fn suite_less_rewind_can_restore_import_snapshot_without_claiming_acceptance() {
    let (dir, ws) = fixture();
    let checkpoint = checkpoints::capture(&ws).unwrap();
    let mut p = proposal(&ws);
    p.edits.push(Edit {
        path: "user/added.custom.yaml".into(),
        expected_sha256: None,
        content: "patch: {}\n".into(),
    });
    p.apply(&ws).unwrap();
    accept_writeback_fixture(&ws);
    ws.apply_to_user(&ws.preview_apply_to_user().unwrap())
        .unwrap();
    checkpoints::restore(&ws, &checkpoint).unwrap();
    assert!(!ws.root.join("suite.json").exists());
    assert!(ws.diff().unwrap().is_empty());
    assert!(testing::require_pass(&ws).is_err());
    assert!(testing::load_suite(&ws)
        .err()
        .unwrap()
        .to_string()
        .contains("suite.json"));
    let preview = ws.preview_apply_to_user().unwrap();
    assert!(preview.text.contains("NOT acceptance-tested"));
    assert!(preview.text.contains("added.custom.yaml"));
    // A later edit cannot use this exception, even with a saved preview.
    let copy = ws.root.join("work/user/test.custom.yaml");
    fs::write(&copy, "patch: {later: true}\n").unwrap();
    assert!(ws.preview_apply_to_user().is_err());
    assert!(ws.apply_to_user(&preview).is_err());
    fs::write(&copy, "patch: {}\n").unwrap();
    // Changing live files invalidates consent as usual.
    fs::write(
        dir.path().join("user/test.custom.yaml"),
        "patch: {external: true}\n",
    )
    .unwrap();
    assert!(ws.apply_to_user(&preview).is_err());
    // Existing workspaces from before the revision field remain recoverable.
    write_json(
        &ws.root.join("last-restore.json"),
        &serde_json::json!({"checkpoint": checkpoint, "live_files_unchanged": true}),
    )
    .unwrap();
    let preview = ws.preview_apply_to_user().unwrap();
    ws.apply_to_user(&preview).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("user/test.custom.yaml")).unwrap(),
        "patch: {}\n"
    );
    assert!(!dir.path().join("user/added.custom.yaml").exists());
    assert!(testing::require_pass(&ws).is_err());
}

#[test]
fn import_snapshot_without_rewind_still_requires_acceptance() {
    let (_dir, ws) = fixture();
    assert!(ws.preview_apply_to_user().is_err());
}

#[test]
fn writeback_confirmation_rejects_changed_live_or_copy() {
    let (dir, ws) = fixture();
    proposal(&ws).apply(&ws).unwrap();
    accept_writeback_fixture(&ws);
    let preview = ws.preview_apply_to_user().unwrap();
    let live = dir.path().join("user/test.custom.yaml");
    fs::write(&live, "patch: {external: true}\n").unwrap();
    assert!(ws
        .apply_to_user(&preview)
        .unwrap_err()
        .to_string()
        .contains("LIVE user files changed"));
    assert_eq!(
        fs::read_to_string(&live).unwrap(),
        "patch: {external: true}\n"
    );

    let preview = ws.preview_apply_to_user().unwrap();
    fs::write(
        ws.root.join("work/user/test.custom.yaml"),
        "patch: {later: true}\n",
    )
    .unwrap();
    accept_writeback_fixture(&ws);
    assert!(ws
        .apply_to_user(&preview)
        .unwrap_err()
        .to_string()
        .contains("COPY changed"));
    assert_eq!(
        fs::read_to_string(&live).unwrap(),
        "patch: {external: true}\n"
    );
}

#[cfg(unix)]
#[test]
fn runner_isolates_cleanup_and_propagates_exit_status() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, ws) = fixture();
    let runtime = dir.path().join("runtime with spaces");
    fs::create_dir(&runtime).unwrap();
    fs::write(runtime.join("schema_tester.lua"), "-- fake runner").unwrap();
    let lua = runtime.join("lua");
    fs::write(&lua, "#!/bin/sh\ntest -f suite.lua || exit 5\ntest -f user/test.custom.yaml || exit 6\nrm user/test.custom.yaml\necho passed\nexit 0\n").unwrap();
    fs::set_permissions(&lua, fs::Permissions::from_mode(0o755)).unwrap();
    write_json(&ws.root.join("suite.json"), &suite()).unwrap();
    assert!(testing::run(&ws, &runtime, None, false, 5)
        .unwrap()
        .starts_with("PASS"));
    testing::require_pass(&ws).unwrap();
    assert!(ws.root.join("work/user/test.custom.yaml").is_file());
    fs::write(&lua, "#!/bin/sh\nexit 7\n").unwrap();
    assert!(testing::run(&ws, &runtime, None, false, 5)
        .unwrap()
        .starts_with("FAIL"));
    assert!(testing::require_pass(&ws).is_err());
}

#[test]
fn overlapping_workspace_cannot_be_initialized() {
    let (dir, _ws) = fixture();
    assert!(Workspace::init(
        &dir.path().join("user/nested"),
        &dir.path().join("user"),
        &dir.path().join("shared"),
    )
    .is_err());
}

#[test]
fn complete_proposal_is_validated_before_any_edit() {
    let (_dir, ws) = fixture();
    let mut p = proposal(&ws);
    p.edits.push(Edit {
        path: "../outside".into(),
        expected_sha256: None,
        content: "bad".into(),
    });
    assert!(p.apply(&ws).is_err());
    assert_eq!(
        fs::read_to_string(ws.root.join("work/user/test.custom.yaml")).unwrap(),
        "patch: {}\n"
    );
}

#[test]
fn ai_context_round_trip_only_saves_an_unapplied_proposal() {
    ai_context_round_trip(ai::Api::ChatCompletions);
}

#[test]
fn responses_context_round_trip_only_saves_an_unapplied_proposal() {
    ai_context_round_trip(ai::Api::Responses);
}

#[test]
fn llm_cancel_interrupts_waiting_for_headers() {
    llm_cancel_transport("headers");
}

#[test]
fn llm_cancel_interrupts_partial_json_body() {
    llm_cancel_transport("json");
}

#[test]
fn llm_cancel_interrupts_responses_stream() {
    llm_cancel_transport("sse");
}

#[test]
fn llm_cancel_interrupts_error_body() {
    llm_cancel_transport("error");
}

#[test]
fn llm_cancel_interrupts_later_context_round() {
    llm_cancel_transport("context");
}

fn llm_cancel_transport(mode: &'static str) {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::{mpsc, Arc},
        thread,
        time::{Duration, Instant},
    };
    let (dir, ws) = fixture();
    let ws = Arc::new(ws);
    let revision = ws.revision().unwrap();
    fs::write(ws.root.join("proposal.json"), "previous proposal").unwrap();
    fs::write(ws.root.join("request.txt"), "previous request").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let (ready_tx, ready_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        for round in 0..if mode == "context" { 2 } else { 1 } {
            let started = Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && started.elapsed() < Duration::from_secs(10) =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("cancellation mock accept failed: {error}"),
                }
            };
            // Windows accepted sockets can inherit the listener's nonblocking
            // mode. The disconnect assertion below must wait for the peer FIN.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(!line.is_empty());
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse().unwrap();
                    }
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            drop(reader);
            if mode == "context" && round == 0 {
                let body = serde_json::json!({"choices":[{"message":{"content":"{\"read\":[\"user/test.custom.yaml\"]}"}}]}).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                continue;
            }
            match mode {
                "json" => write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100000\r\n\r\n{{").unwrap(),
                "sse" => write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {{\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}}\n\n").unwrap(),
                "error" => write!(stream, "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 100000\r\n\r\n{{").unwrap(),
                _ => {},
            }
            stream.flush().unwrap();
            ready_tx.send(()).unwrap();
            // Cancelling must actually close the HTTP transport, not merely hide
            // a late response while a detached thread keeps running.
            match stream.read(&mut [0]) {
                Ok(0) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                    ) => {}
                other => panic!("cancelled transport was not closed: {other:?}"),
            }
        }
    });
    let cancel = ai::Cancellation::default();
    let worker_cancel = cancel.clone();
    let worker_ws = ws.clone();
    let runtime = dir.path().to_path_buf();
    let options = ai::AiOptions {
        base_url: format!("http://{address}/v1"),
        model: Some("mock-model".into()),
        api_key_env: "RIME_ASSISTANT_TEST_NO_KEY".into(),
        skills: vec![],
        session_key: None,
        user_agent: None,
        api: Some(if mode == "sse" {
            ai::Api::Responses
        } else {
            ai::Api::ChatCompletions
        }),
    };
    let (result_tx, result_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let result = ai::chat_with_cancel(
            Some(&worker_ws),
            &runtime,
            &options,
            &[],
            "Inspect configuration",
            &worker_cancel,
        );
        result_tx.send(result.map(|reply| reply.text)).unwrap();
    });
    ready_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("mock request did not arrive");
    assert!(cancel.cancel());
    let result = result_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("LLM cancellation was not prompt");
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    worker.join().unwrap();
    server.join().unwrap();
    assert_eq!(ws.revision().unwrap(), revision);
    assert_eq!(
        fs::read_to_string(ws.root.join("proposal.json")).unwrap(),
        "previous proposal"
    );
    assert_eq!(
        fs::read_to_string(ws.root.join("request.txt")).unwrap(),
        "previous request"
    );
}

fn ai_context_round_trip(api: ai::Api) {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };
    let (dir, ws) = fixture();
    // Simulate a saved conversation and an external draft edit, then reopen.
    fs::write(
        ws.root.join("work/user/external.yaml"),
        "external_change: true\n",
    )
    .unwrap();
    let mut chat = crate::conversation::Conversation::default();
    chat.push("user", "Earlier request: preserve punctuation".into());
    chat.push(
        "assistant",
        "Earlier answer: punctuation will be preserved".into(),
    );
    chat.save(&ws).unwrap();
    let root = ws.root.clone();
    drop(ws);
    let ws = Workspace::open(&root).unwrap();
    let restored = crate::conversation::Conversation::load(&ws).unwrap();
    fs::create_dir_all(dir.path().join("skills/rime-assistant")).unwrap();
    fs::write(dir.path().join("skills/rime-assistant/SKILL.md"), "---\nname: rime-assistant\ndescription: Workbench reference catalog entry\n---\nWORKBENCH-SKILL-ON-DEMAND-BODY").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let reply = serde_json::to_string(&proposal(&ws)).unwrap();
    fs::write(
        dir.path().join("user/test.custom.yaml"),
        "patch: {live_only: true}\n",
    )
    .unwrap();
    let server = thread::spawn(move || {
        for (i, content) in [
            r#"{"read":["user/test.custom.yaml","shared/test.schema.yaml","baseline/user/test.custom.yaml","live/user/test.custom.yaml","live/user/untracked.yaml","skills/rime-assistant/SKILL.md"]}"#.to_string(),
            reply,
        ]
        .into_iter()
        .enumerate()
        {
            let start = Instant::now();
            let mut stream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(err)
                        if err.kind() == std::io::ErrorKind::WouldBlock
                            && start.elapsed() < Duration::from_secs(10) =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(err) => panic!("mock API round {i}: no connection within 10 seconds or accept failed: {err}"),
                }
            };
            // Accepted sockets inherit nonblocking mode on Windows as well.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut size = 0;
            let mut authorized = false;
            let mut custom_agent = false;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(!line.is_empty());
                if line.starts_with("POST ") {
                    assert!(line.starts_with(match api {
                        ai::Api::ChatCompletions => "POST /v1/chat/completions ",
                        ai::Api::Responses => "POST /v1/responses ",
                    }));
                }
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("authorization") {
                        authorized = value.trim() == "Bearer mock-session-secret";
                    }
                    if name.eq_ignore_ascii_case("content-length") {
                        size = value.trim().parse::<usize>().unwrap();
                    }
                    if name.eq_ignore_ascii_case("user-agent") {
                        custom_agent = value.trim() == "custom-agent/1.0";
                    }
                }
            }
            let mut body = vec![0; size];
            reader.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert!(
                authorized,
                "TUI session key must be used for authentication"
            );
            assert!(!String::from_utf8_lossy(&body).contains("mock-session-secret"));
            assert!(
                custom_agent,
                "custom User-Agent must be sent in every round"
            );
            assert_eq!(request["model"], "mock-model");
            let messages = match api {
                ai::Api::ChatCompletions => &request["messages"],
                ai::Api::Responses => {
                    assert!(request.get("messages").is_none());
                    assert_eq!(request["stream"], true);
                    assert_eq!(request["store"], false);
                    assert_eq!(request["text"]["format"]["type"], "json_object");
                    &request["input"]
                }
            };
            let sent = messages.as_array().unwrap();
            let system = sent[0]["content"].as_str().unwrap();
            assert!(system.contains("Workbench reference catalog entry"));
            assert!(!system.contains("WORKBENCH-SKILL-ON-DEMAND-BODY"));
            if i == 0 { assert!(!String::from_utf8_lossy(&body).contains("WORKBENCH-SKILL-ON-DEMAND-BODY")); }
            assert!(sent.iter().any(|m| m["role"] == "user" && m["content"] == "Earlier request: preserve punctuation"));
            assert!(sent.iter().any(|m| m["role"] == "assistant" && m["content"] == "Earlier answer: punctuation will be preserved"));
            let context = sent.iter().find_map(|m| m["content"].as_str().filter(|s| s.starts_with("Workspace available:"))).unwrap();
            assert!(context.contains("Conversation history supplied: 2 of 2"));
            assert!(context.contains("added: user/external.yaml"));
            assert!(context.contains("+external_change: true"));
            assert!(context.contains("LIVE-to-COPY status"));
            assert!(context.contains("user/test.custom.yaml: live=present, copy=present"));
            if i == 1 {
                let text = messages.as_array().unwrap().last().unwrap()["content"]
                    .as_str()
                    .unwrap();
                assert!(text.contains(&hash(b"patch: {}\n")));
                assert!(text.contains("patch: {}"));
                assert!(text.contains("baseline/user/test.custom.yaml"));
                assert!(text.contains("live/user/test.custom.yaml"));
                assert!(text.contains("live_only: true"));
                let files: serde_json::Value = serde_json::from_str(text).unwrap();
                assert!(files[4]["error"].as_str().unwrap().contains("unavailable"));
                assert!(files[5]["content"].as_str().unwrap().contains("WORKBENCH-SKILL-ON-DEMAND-BODY"));
            }
            let mut envelope = match api {
                ai::Api::ChatCompletions => {
                    serde_json::json!({"choices":[{"message":{"content":content,"reasoning_content":"not consumed"}}]})
                }
                ai::Api::Responses => {
                    serde_json::json!({"status":"completed","output":[{"type":"reasoning","summary":[{"text":"not consumed"}]},{"type":"message","role":"assistant","content":[{"type":"output_text","text":content}]}]})
                }
            };
            envelope["usage"] = match api {
                ai::Api::ChatCompletions => serde_json::json!({"prompt_tokens":100,"completion_tokens":20,"total_tokens":120}),
                ai::Api::Responses => serde_json::json!({"input_tokens":100,"output_tokens":20,"total_tokens":120}),
            };
            let (content_type, body) = match api {
                ai::Api::ChatCompletions => ("application/json", serde_json::to_string(&envelope).unwrap()),
                ai::Api::Responses => ("text/event-stream", format!("data: {}\n\n", serde_json::json!({"type":"response.completed", "response":envelope}))),
            };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let options = ai::AiOptions {
        base_url: format!("http://{address}/v1"),
        model: Some("mock-model".into()),
        api_key_env: "RIME_ASSISTANT_TEST_NO_KEY".into(),
        skills: vec![],
        session_key: Some("mock-session-secret".into()),
        user_agent: Some("custom-agent/1.0".into()),
        api: Some(api),
    };
    let result = ai::chat(
        Some(&ws),
        dir.path(),
        &options,
        &restored.messages,
        "Set page size to 9",
    );
    let server_result = server.join();
    // Report the client error first instead of masking it with the fixture's
    // accept timeout (WSAEWOULDBLOCK/10035 on Windows).
    let result = result.unwrap_or_else(|err| panic!("mock API client failed: {err:#}"));
    server_result.expect("mock API server failed; see its assertion above");
    assert!(result.text.contains("NOT applied"));
    assert_eq!(result.usage.requests, 2);
    assert_eq!(result.usage.input, Some(200));
    assert_eq!(result.usage.output, Some(40));
    assert_eq!(result.usage.total, Some(240));
    assert_eq!(result.usage.cost, None);
    assert!(ws.root.join("proposal.json").is_file());
    assert!(!ws.root.join("suite.json").exists());
    assert!(!ws.diff().unwrap().contains("page_size"));
    assert!(!fs::read_to_string(ws.root.join("proposal.json"))
        .unwrap()
        .contains("not consumed"));
    Proposal::load(&ws).unwrap().apply(&ws).unwrap();
    assert!(ws.diff().unwrap().contains("page_size"));
}

#[cfg(unix)]
#[test]
fn generated_link_aliases_in_excluded_build_are_not_imported() {
    use std::os::unix::fs::symlink;
    let (dir, _ws) = fixture();
    symlink(dir.path().join("user"), dir.path().join("user/build/link")).unwrap();
    let ws = Workspace::init(
        &dir.path().join("filtered"),
        &dir.path().join("user"),
        &dir.path().join("shared"),
    )
    .unwrap();
    assert!(!ws.root.join("work/user/build").exists());
}

#[cfg(unix)]
#[test]
fn runner_timeout_cannot_produce_acceptance() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, ws) = fixture();
    let runtime = dir.path().join("runtime");
    fs::create_dir(&runtime).unwrap();
    fs::write(runtime.join("schema_tester.lua"), "-- fake").unwrap();
    let lua = runtime.join("lua");
    // Shell builtin loop avoids leaving any child processes behind in the test itself.
    fs::write(&lua, "#!/bin/sh\nwhile :; do :; done\n").unwrap();
    fs::set_permissions(&lua, fs::Permissions::from_mode(0o755)).unwrap();
    write_json(&ws.root.join("suite.json"), &suite()).unwrap();
    let output = testing::run(&ws, &runtime, None, false, 1).unwrap();
    assert!(output.starts_with("FAIL"));
    let report: testing::Report =
        serde_json::from_slice(&fs::read(ws.root.join("reports/latest.json")).unwrap()).unwrap();
    assert!(report.timed_out);
    assert!(testing::require_pass(&ws).is_err());
}
