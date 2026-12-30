use crate::workspace::{copy_tree, hash, read_text, write_json, Workspace};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    process::Stdio,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub schema_id: String,
    pub cases: Vec<Case>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    pub send: String,
    #[serde(default)]
    pub options: BTreeMap<String, bool>,
    pub assertions: Vec<Assertion>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Assertion {
    Candidate { index: usize, text: String },
    CandidateContains { text: String },
    CandidateCount { value: usize },
    PageSize { value: usize },
    Commit { text: String },
    Preedit { text: String },
    AsciiMode { value: bool },
}

/// Decimal byte escapes are valid on Lua 5.1/5.4 and cannot inject Lua source.
pub fn lua_string(s: &str) -> String {
    format!(
        "\"{}\"",
        s.as_bytes()
            .iter()
            .map(|b| format!("\\{b:03}"))
            .collect::<String>()
    )
}

impl Assertion {
    fn lua(&self) -> String {
        match self {
            Self::Candidate { index, text } => format!("(cand[{index}] ~= nil and cand[{index}].text == {})", lua_string(text)),
            Self::CandidateContains { text } => format!("(function() for _, c in ipairs(cand) do if c.text == {} then return true end end return false end)()", lua_string(text)),
            Self::CandidateCount { value } => format!("(ctx.menu.num_candidates == {value})"),
            Self::PageSize { value } => format!("(ctx.menu.page_size == {value})"),
            Self::Commit { text } => format!("(commit.text == {})", lua_string(text)),
            Self::Preedit { text } => format!("(ctx.composition.preedit == {})", lua_string(text)),
            Self::AsciiMode { value } => format!("(status.is_ascii_mode == {value})"),
        }
    }
}

impl Suite {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.schema_id.is_empty()
                && self
                    .schema_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "acceptance suite needs a valid schema_id to run a concrete scheme"
        );
        ensure!(
            !self.cases.is_empty() && self.cases.len() <= 64,
            "suite needs 1..64 cases"
        );
        for case in &self.cases {
            ensure!(
                !case.name.trim().is_empty() && !case.send.is_empty() && case.send.len() <= 4096,
                "invalid test case"
            );
            ensure!(
                !case.assertions.is_empty() && case.assertions.len() <= 32,
                "each case needs 1..32 assertions"
            );
            for a in &case.assertions {
                if let Assertion::Candidate { index, .. } = a {
                    ensure!((1..=100).contains(index), "candidate index must be 1..100");
                }
                match a {
                    Assertion::CandidateCount { value } => {
                        ensure!(*value <= 100, "candidate_count must be 0..100")
                    }
                    Assertion::PageSize { value } => {
                        ensure!((1..=100).contains(value), "page_size must be 1..100")
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn lua(&self) -> String {
        let mut out = String::new();
        // schema_tester displays strings verbatim, but named functions compactly.
        // Keep the typed suite format; only the generated Lua uses helpers.
        for (i, case) in self.cases.iter().enumerate() {
            let expr = case
                .assertions
                .iter()
                .map(Assertion::lua)
                .collect::<Vec<_>>()
                .join(" and ");
            out.push_str(&format!(
                "local function case_{:03}()\n  return {expr}\nend\n",
                i + 1
            ));
        }
        out.push_str(&format!("return {{schema_id={}, user_data_dir='user', shared_data_dir='shared', log_dir='log', deploy={{\n", lua_string(&self.schema_id)));
        for (i, case) in self.cases.iter().enumerate() {
            let options = case
                .options
                .iter()
                .map(|(k, v)| format!("[{}]={v}", lua_string(k)))
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(
                "[{}]={{options={{{options}}},tests={{{{send={},assert=case_{:03}}}}}}},\n",
                lua_string(&format!("{:03}: {}", i + 1, case.name)),
                lua_string(&case.send),
                i + 1
            ));
        }
        out.push_str("}}\n");
        out
    }
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub revision: String,
    pub suite_sha256: String,
    pub baseline: bool,
    pub passed: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub cases: usize,
    pub run: String,
    pub runtime: String,
    pub lua: String,
}

pub fn load_suite(ws: &Workspace) -> Result<Suite> {
    let path = ws.root.join("suite.json");
    let text = read_text(&path, 256 * 1024).with_context(|| format!(
        "Cannot read acceptance suite {}. Create test cases for the current COPY before /test. After rewinding to the import snapshot without a suite, use /apply-live to review an untested snapshot restoration.", crate::ui::display_path(&path)
    ))?;
    let suite: Suite = serde_json::from_str(&text).context("invalid acceptance suite.json")?;
    suite.validate()?;
    Ok(suite)
}

pub fn require_pass(ws: &Workspace) -> Result<()> {
    let report: Report = serde_json::from_str(
        &read_text(&ws.root.join("reports/latest.json"), 64 * 1024)
            .context("No readable acceptance report (reports/latest.json); run /test before writing live files")?,
    )?;
    ensure!(
        report.passed && !report.baseline,
        "latest acceptance run did not pass"
    );
    ensure!(
        report.revision == ws.revision()?,
        "workspace changed since acceptance; rerun tests"
    );
    let suite = load_suite(ws)?;
    ensure!(
        report.suite_sha256 == hash(&serde_json::to_vec(&suite)?),
        "suite changed since acceptance; rerun tests"
    );
    Ok(())
}

/// Strip terminal controls for display in the assistant, not in the raw log files.
fn plain_test_output(text: &str) -> String {
    struct PlainText(String);

    impl vte::Perform for PlainText {
        fn print(&mut self, c: char) {
            self.0.push(c);
        }

        fn execute(&mut self, byte: u8) {
            if matches!(byte, b'\n' | b'\r' | b'\t') {
                self.0.push(char::from(byte));
            }
        }
    }

    let mut output = PlainText(String::with_capacity(text.len()));
    let mut parser = vte::Parser::new();
    for byte in text.bytes() {
        parser.advance(&mut output, byte);
    }
    output.0
}

pub fn run(
    ws: &Workspace,
    runtime: &Path,
    lua: Option<&Path>,
    baseline: bool,
    timeout: u64,
) -> Result<String> {
    ensure!(
        (1..=600).contains(&timeout),
        "timeout must be 1..600 seconds"
    );
    let revision = ws.revision()?;
    let suite = load_suite(ws)?;
    let runtime = runtime.canonicalize().context("runtime directory")?;
    ensure!(
        runtime.join("schema_tester.lua").is_file(),
        "runtime must contain schema_tester.lua"
    );
    let lua = match lua {
        Some(p) => p
            .canonicalize()
            .context("Lua executable (use a file path, not a PATH command)")?,
        None => runtime
            .join(if cfg!(windows) { "lua.exe" } else { "lua" })
            .canonicalize()
            .context("bundled lua missing; use --lua /path/to/lua")?,
    };
    // Invalidate an earlier acceptance before attempting any new draft run, including setup errors.
    fs::create_dir_all(ws.root.join("reports"))?;
    if !baseline {
        write_json(
            &ws.root.join("reports/latest.json"),
            &serde_json::json!({"revision":revision,"suite_sha256":"","baseline":false,"passed":false,"exit_code":null,"timed_out":false,"cases":suite.cases.len(),"run":"setup","runtime":runtime,"lua":lua}),
        )?;
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let name = format!("{}-{stamp}", if baseline { "baseline" } else { "draft" });
    let run = ws.root.join("runs").join(&name);
    fs::create_dir_all(&run)?;
    let source = ws.root.join(if baseline { "baseline" } else { "work" });
    copy_tree(&source.join("user"), &run.join("user"), true)?;
    copy_tree(&source.join("shared"), &run.join("shared"), true)?;
    fs::create_dir(run.join("log"))?;
    fs::write(run.join("suite.lua"), suite.lua())?;
    let stdout_path = ws.root.join("reports").join(format!("{name}.stdout.log"));
    let stderr_path = ws.root.join("reports").join(format!("{name}.stderr.log"));
    let mut cmd = crate::lua_process::command(&lua, &runtime, &run)?;
    cmd.arg(crate::lua_process::child_path(&runtime.join("schema_tester.lua"))?)
        .arg("suite.lua")
        .stdin(Stdio::null())
        .stdout(fs::File::create(&stdout_path)?)
        .stderr(fs::File::create(&stderr_path)?);
    let mut child = cmd.spawn().context("start schema_tester")?;
    let start = Instant::now();
    let (status, timed_out) = loop {
        if let Some(status) = child.try_wait()? {
            break (status, false);
        }
        let oversized =
            fs::metadata(&stdout_path)?.len() + fs::metadata(&stderr_path)?.len() > 8 * 1024 * 1024;
        if start.elapsed() >= Duration::from_secs(timeout) || oversized {
            child.kill()?;
            break (child.wait()?, true);
        }
        thread::sleep(Duration::from_millis(50));
    };
    // glog creates severity aliases as symlinks. Remove only those generated link
    // entries, never follow them; the actual timestamped log files are retained.
    for entry in walkdir::WalkDir::new(run.join("log"))
        .follow_links(false)
        .min_depth(1)
    {
        let entry = entry?;
        if entry.file_type().is_symlink() {
            fs::remove_file(entry.path())?;
        }
    }
    let stdout = plain_test_output(&fs::read_to_string(&stdout_path).unwrap_or_default());
    let stderr = plain_test_output(&fs::read_to_string(&stderr_path).unwrap_or_default());
    let report = Report {
        revision: revision.clone(),
        suite_sha256: hash(&serde_json::to_vec(&suite)?),
        baseline,
        passed: status.success() && !timed_out && ws.revision()? == revision,
        exit_code: status.code(),
        timed_out,
        cases: suite.cases.len(),
        run: format!("runs/{name}"),
        runtime: runtime.display().to_string(),
        lua: lua.display().to_string(),
    };
    write_json(
        &ws.root.join("reports").join(format!("{name}.json")),
        &report,
    )?;
    write_json(
        &ws.root.join("reports").join(if baseline {
            "baseline.json"
        } else {
            "latest.json"
        }),
        &report,
    )?;
    // Keep Rime's deployment logs next to the report for export, without changing work/user.
    copy_tree(
        &run.join("log"),
        &ws.root.join("reports").join(format!("{name}-rime")),
        false,
    )?;
    Ok(format!("{} | {} cases | exit {:?} | timeout/output limit: {}\nReport: reports/{name}.json\n\n{stdout}\n{stderr}", if report.passed { "PASS" } else { "FAIL" }, report.cases, report.exit_code, timed_out))
}

#[cfg(test)]
mod assertion_tests {
    use super::*;

    #[test]
    fn test_output_strips_ansi_colors_and_preserves_chinese_layout() {
        assert_eq!(
            plain_test_output("\x1b[36m继承全局六项菜单\x1b[0m\n\t\x1b[32mpassed\x1b[0m\r\n"),
            "继承全局六项菜单\n\tpassed\r\n"
        );
        let plain = "普通中文逗号，ASCII [36m\n";
        assert_eq!(plain_test_output(plain), plain);
    }

    #[test]
    fn test_output_strips_other_terminal_controls() {
        assert_eq!(
            plain_test_output("\x1b]0;window title\x07\x1b[2J结果：\x1b]8;;https://example.com\x1b\\报告\x1b]8;;\x1b\\\x07"),
            "结果：报告"
        );
    }

    #[test]
    fn generated_cases_use_short_named_functions_without_dropping_checks() {
        let suite = Suite {
            schema_id: "test".into(),
            cases: (0..2)
                .map(|i| Case {
                    name: format!("case {i}"),
                    send: "abc".into(),
                    options: BTreeMap::from([("ascii_mode".into(), false)]),
                    assertions: vec![
                        Assertion::CandidateContains {
                            text: "很长的候选词".repeat(20),
                        },
                        Assertion::PageSize { value: 8 },
                    ],
                })
                .collect(),
        };
        suite.validate().unwrap();
        let lua = suite.lua();
        for i in 1..=2 {
            assert!(lua.contains(&format!("local function case_{i:03}()\n  return ")));
            let row = lua
                .lines()
                .find(|line| line.contains(&format!("assert=case_{i:03}")))
                .unwrap();
            assert!(row.len() < 256);
            assert!(row.contains(&format!("[{}]=false", lua_string("ascii_mode"))));
            assert!(!row.contains("ipairs"));
        }
        assert_eq!(lua.matches("ipairs(cand)").count(), 2);
        assert_eq!(lua.matches("and (ctx.menu.page_size == 8)").count(), 2);
        assert_eq!(
            lua.matches(&lua_string(&"很长的候选词".repeat(20))).count(),
            2
        );
    }

    #[test]
    fn menu_assertions_check_runtime_menu_not_preedit_or_candidate_rank() {
        for (kind, field) in [
            ("candidate_count", "num_candidates"),
            ("page_size", "page_size"),
        ] {
            let assertion: Assertion =
                serde_json::from_value(serde_json::json!({"kind": kind, "value": 8})).unwrap();
            assert_eq!(assertion.lua(), format!("(ctx.menu.{field} == 8)"));
            let suite = Suite {
                schema_id: "test".into(),
                cases: vec![Case {
                    name: "menu size".into(),
                    send: "/tq".into(),
                    options: BTreeMap::new(),
                    assertions: vec![assertion],
                }],
            };
            suite.validate().unwrap();
            let lua = suite.lua();
            assert!(lua.contains(&format!(
                "local function case_001()\n  return (ctx.menu.{field} == 8)\nend"
            )));
            assert!(lua.contains("assert=case_001"));
            assert!(!lua.contains("assert=\""));
            let restored: Suite =
                serde_json::from_str(&serde_json::to_string(&suite).unwrap()).unwrap();
            restored.validate().unwrap();
        }
    }

    #[test]
    fn menu_assertion_bounds_reject_invalid_sizes_but_allow_no_candidates() {
        let mut suite = Suite {
            schema_id: "test".into(),
            cases: vec![Case {
                name: "bounds".into(),
                send: "a".into(),
                options: BTreeMap::new(),
                assertions: vec![Assertion::CandidateCount { value: 0 }],
            }],
        };
        suite.validate().unwrap();
        for assertion in [
            Assertion::CandidateCount { value: 101 },
            Assertion::PageSize { value: 0 },
            Assertion::PageSize { value: 101 },
        ] {
            suite.cases[0].assertions = vec![assertion];
            assert!(suite.validate().is_err());
        }
    }
}
