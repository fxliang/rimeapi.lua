//! UI-only localization. Never run translations over user/model text or paths.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-CN")]
    Simplified,
    #[serde(rename = "zh-TW")]
    Traditional,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Simplified, Self::Traditional, Self::English];

    pub fn name(self) -> &'static str {
        match self {
            Self::Simplified => "简体中文",
            Self::Traditional => "繁體中文",
            Self::English => "English",
        }
    }
}

// Shared with background operations so their program-generated notices use the
// same language. Tests use explicit language arguments, not this global state.
static LANGUAGE: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Language {
    match LANGUAGE.load(Ordering::Relaxed) {
        1 => Language::Simplified,
        2 => Language::Traditional,
        _ => Language::English,
    }
}

pub fn set(language: Language) {
    LANGUAGE.store(language as u8, Ordering::Relaxed);
}

pub fn text(source: &str) -> &str {
    translate(current(), source)
}

pub(crate) fn translate(language: Language, source: &str) -> &str {
    let column = match language {
        Language::English => return source,
        Language::Simplified => 1,
        Language::Traditional => 2,
    };
    CATALOG
        .iter()
        .find(|row| row[0] == source)
        .map_or(source, |row| row[column])
}

/// Formatted UI messages are translated before interpolation; values stay intact.
#[macro_export]
macro_rules! ui_format {
    ($en:literal, $cn:literal, $tw:literal $(, $arg:expr)* $(,)?) => {
        match $crate::i18n::current() {
            $crate::i18n::Language::English => format!($en $(, $arg)*),
            $crate::i18n::Language::Simplified => format!($cn $(, $arg)*),
            $crate::i18n::Language::Traditional => format!($tw $(, $arg)*),
        }
    };
}

pub fn choose(screen: &mut crate::ui::Screen) -> anyhow::Result<()> {
    let entries = Language::ALL.map(|language| language.name().to_owned());
    let selected = Language::ALL
        .iter()
        .position(|language| *language == current())
        .unwrap_or(0);
    if let Some(index) = crate::providers::choose(
        screen,
        "Language / 语言 / 語言",
        &entries,
        selected,
        "↑↓ choose | Enter select | Esc cancel",
    )? {
        let path = crate::preferences::config_path().ok_or_else(|| {
            anyhow::anyhow!(text("No user config directory available").to_owned())
        })?;
        if let Some(language) = save_selection(&path, Some(index))? {
            set(language);
        }
    }
    Ok(())
}

fn save_selection(
    path: &std::path::Path,
    selected: Option<usize>,
) -> anyhow::Result<Option<Language>> {
    let Some(index) = selected else {
        return Ok(None);
    };
    let language = *Language::ALL
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("Invalid language selection"))?;
    // Preserve other preferences; never overwrite malformed settings. Change
    // the active language only after persistence succeeds. Esc changes nothing.
    let mut prefs = crate::preferences::Preferences::load(path)?;
    prefs.language = language;
    prefs.save(path)?;
    Ok(Some(language))
}

const CATALOG: &[[&str; 3]] = &[
    ["Paste mode · Enter newline · Ctrl+S send · Ctrl+P exit", "粘贴模式 · Enter 换行 · Ctrl+S 发送 · Ctrl+P 退出", "貼上模式 · Enter 換行 · Ctrl+S 傳送 · Ctrl+P 離開"],
    ["Pasted text exceeds the 16 KB input limit; paste was not inserted.", "粘贴内容超过 16 KB 输入上限，未插入。", "貼上內容超過 16 KB 輸入上限，未插入。"],
    ["LLM request cancelled. Current input draft kept.", "已取消模型请求，当前输入草稿已保留。", "已取消模型請求，目前輸入草稿已保留。"],
    ["Cancelling LLM request…", "正在取消模型请求…", "正在取消模型請求…"],
    ["Esc cancel LLM request", "Esc 取消模型请求", "Esc 取消模型請求"],
    ["IMPORT SNAPSHOT RESTORATION — NOT acceptance-tested. Rewind restored the exact imported configuration without suite.json. This explicitly restores tracked LIVE files to that snapshot; it does not certify input-method behavior.\n\n", "导入快照恢复 — 未经验收测试。回退已恢复不含 suite.json 的完整导入配置。此操作将真实目录中已跟踪的文件恢复到该快照，不代表输入法行为已通过验证。\n\n", "匯入快照還原 — 未經驗收測試。回復已還原不含 suite.json 的完整匯入設定。此操作將實際目錄中已追蹤的檔案還原至該快照，不代表輸入法行為已通過驗證。\n\n"],
    ["Total tokens ↑— ↓— · cache —", "累计 token ↑— ↓— · 缓存 —", "累計 token ↑— ↓— · 快取 —"],
    ["Total tokens ↑— ↓— · total — · cache — · reasoning — · Enter send · Alt+Enter newline · / menu", "累计 token ↑— ↓— · 总计 — · 缓存 — · 推理 — · Enter 发送 · Alt+Enter 换行 · / 菜单", "累計 token ↑— ↓— · 總計 — · 快取 — · 推理 — · Enter 傳送 · Alt+Enter 換行 · / 選單"],
    ["User-Agent (blank = default; custom sent verbatim, include /version if required)", "User-Agent（留空使用默认值；自定义值原样发送，可按需添加 /版本）", "User-Agent（留空使用預設值；自訂值原樣傳送，可依需要加上 /版本）"],
    ["API settings\nKey is saved locally, never in the workspace or exports.", "API 设置\n密钥保存在本机，不写入工作区或导出文件。", "API 設定\n金鑰儲存於本機，不寫入工作區或匯出檔案。"],
    ["Workspaces are managed inside ~/.rime-assistant/workspaces/; test tools are auto-detected.\nSources are copied, never overwritten. File isolation is NOT OS sandboxing.", "工作区保存在 ~/.rime-assistant/workspaces/ 中，自动检测测试工具。\n源文件仅复制，不会覆盖。文件隔离不是操作系统沙箱。", "工作區儲存於 ~/.rime-assistant/workspaces/ 中，自動偵測測試工具。\n來源檔案僅複製，不會覆寫。文件隔離不是作業系統沙箱。"],
    ["Tell me what you want to do with Rime.\n\n/directories  set user/shared working directories\n/provider     connect an API provider\n/model        choose a model\n/language     choose interface language\n\nType a message and press Enter to send to the selected API. Available files may be included.\nWork on copies; writing live files requires separate confirmation.", "告诉我你想对 Rime 做什么。\n\n/directories  设置用户/共享工作目录\n/provider     连接 API 供应商\n/model        选择模型\n/language     切换界面语言\n\n输入消息并按 Enter 发送到所选 API，可能包含可用的文件内容。\n在副本中工作，写回真实文件需要单独确认。", "告訴我你想對 Rime 做什麼。\n\n/directories  設定使用者/共用工作目錄\n/provider     連線 API 供應商\n/model        選擇模型\n/language     切換介面語言\n\n輸入訊息並按 Enter 傳送到所選 API，可能包含可用的檔案內容。\n在副本中工作，寫回實際檔案需要單獨確認。"],
    ["You", "你", "你"],
    ["Assistant", "助手", "助理"],
    ["Custom API", "自定义 API", "自訂 API"],
    ["not set", "未设置", "未設定"],
    ["User: ", "用户目录：", "使用者目錄："],
    ["Shared: ", "共享目录：", "共用目錄："],
    ["Provider", "供应商", "供應商"],
    ["Model", "模型", "模型"],
    ["/model to choose", "/model 选择模型", "/model 選擇模型"],
    ["Message · Enter send · Alt+Enter newline", "输入消息 · Enter 发送 · Alt+Enter 换行", "輸入訊息 · Enter 傳送 · Alt+Enter 換行"],
    ["expand", "展开", "展開"],
    ["collapse", "收起", "收合"],
    [" · actions / rewind", " · 操作 / 回退", " · 操作 / 回復"],
    ["▌ Confirmation required", "▌ 需要确认", "▌ 需要確認"],
    ["[ Confirm ]", "[ 确认 ]", "[ 確認 ]"],
    ["[ Cancel ]", "[ 取消 ]", "[ 取消 ]"],
    ["Cancel", "取消", "取消"],
    ["Commands · ↑↓ / Tab / Enter", "命令 · ↑↓ / Tab / Enter", "指令 · ↑↓ / Tab / Enter"],
    ["Rewind to BEFORE this input (copy only)", "回到此输入之前（仅副本）", "回到此輸入之前（僅副本）"],
    ["Message actions · Enter select · Esc close", "消息操作 · Enter 选择 · Esc 关闭", "訊息操作 · Enter 選擇 · Esc 關閉"],
    ["Apply the displayed diff to the COPY? Enter apply · Esc keep proposal", "将所示修改应用到副本？Enter 应用 · Esc 保留提案", "將所示修改套用至副本？Enter 套用 · Esc 保留提案"],
    ["Write the reviewed COPY to LIVE user files (see test/restoration status above)? Enter apply · Esc cancel", "将已审阅的副本写入真实用户目录（请查看上方测试/恢复状态）？Enter 写回 · Esc 取消", "將已檢閱的副本寫入實際使用者目錄（請查看上方測試/還原狀態）？Enter 寫回 · Esc 取消"],
    ["Run trusted Lua/plugins with host permissions? Enter run · Esc cancel", "以本机权限运行可信 Lua/插件？Enter 运行 · Esc 取消", "以本機權限執行可信 Lua/外掛？Enter 執行 · Esc 取消"],
    ["Delete runs/ cache only? Draft and reports kept. Enter clear · Esc cancel", "仅删除 runs/ 缓存？保留草稿和报告。Enter 清理 · Esc 取消", "僅刪除 runs/ 快取？保留草稿和報告。Enter 清理 · Esc 取消"],
    ["Clear conversation, input history, token totals, rewind checkpoints and test cache? Current edits, proposals, tests and reports kept. Live files unchanged. Enter clear · Esc cancel", "清空对话、输入历史、累计 token 统计、回退检查点和测试缓存？保留修改、提案、测试和报告，不改真实文件。Enter 清空 · Esc 取消", "清空對話、輸入歷史、累計 token 統計、回復檢查點和測試快取？保留修改、提案、測試和報告，不改實際檔案。Enter 清空 · Esc 取消"],
    ["Rewind copied files and conversation to BEFORE this input? Live files NOT reverted. Rerun tests, or review /apply-live for a suite-less import snapshot restoration. Enter rewind · Esc cancel", "回退副本及对话到此输入之前？不回退真实文件。之后重新测试；无测试用例的导入快照可用 /apply-live 审阅恢复。Enter 回退 · Esc 取消", "回復副本及對話到此輸入之前？不回復實際檔案。之後重新測試；無測試案例的匯入快照可用 /apply-live 檢閱還原。Enter 回復 · Esc 取消"],
    ["/directories — set user/shared working directories", "/directories — 设置用户/共享工作目录", "/directories — 設定使用者/共用工作目錄"],
    ["/workspace — import/open copied resources", "/workspace — 导入/打开资源副本", "/workspace — 匯入/開啟資源副本"],
    ["/provider — connect or manage providers", "/provider — 连接或管理供应商", "/provider — 連線或管理供應商"],
    ["/model — choose provider/model", "/model — 选择供应商/模型", "/model — 選擇供應商/模型"],
    ["/settings — API settings", "/settings — API 设置", "/settings — API 設定"],
    ["/language — choose interface language", "/language — 切换界面语言", "/language — 切換介面語言"],
    ["/diff — inspect changes", "/diff — 查看修改", "/diff — 查看修改"],
    ["/review — inspect saved proposal", "/review — 查看已保存提案", "/review — 查看已儲存提案"],
    ["/apply — review then apply to copy", "/apply — 审阅后应用到副本", "/apply — 檢閱後套用至副本"],
    ["/apply-live — apply verified changes to the live user directory", "/apply-live — 审阅并写回真实用户目录", "/apply-live — 檢閱並寫回實際使用者目錄"],
    ["/test — run acceptance tests", "/test — 运行验收测试", "/test — 執行驗收測試"],
    ["/try — try the current copy in a floating Rime console", "/try — 在 Rime 浮动控制台试用当前副本", "/try — 在 Rime 浮動主控台試用目前副本"],
    ["Try copy · exit: finish · Ctrl+]: close", "试用副本 · exit 结束 · Ctrl+] 关闭", "試用副本 · exit 結束 · Ctrl+] 關閉"],
    ["Tab complete · ↑↓ history · Shift+PgUp/PgDn scroll", "Tab 补全 · ↑↓ 历史 · Shift+PgUp/PgDn 滚动", "Tab 補全 · ↑↓ 歷史 · Shift+PgUp/PgDn 捲動"],
    ["Trial console finished. Live files and working copy unchanged.", "试用已结束，真实文件和工作副本未改动。", "試用已結束，實際檔案和工作副本未改動。"],
    ["/export — export accepted changes", "/export — 导出验收通过的修改", "/export — 匯出驗收通過的修改"],
    ["/clear — clear conversation, rewind history and test cache (keep edits)", "/clear — 清空对话、回退历史和测试缓存（保留修改）", "/clear — 清空對話、回復歷史和測試快取（保留修改）"],
    ["/clean-cache — delete disposable test copies", "/clean-cache — 删除临时测试副本", "/clean-cache — 刪除暫存測試副本"],
    ["/fold — expand/collapse the latest long message (Ctrl+O)", "/fold — 展开/收起最近的长消息（Ctrl+O）", "/fold — 展開/收合最近的長訊息（Ctrl+O）"],
    ["/rewind — choose the latest input checkpoint to rewind", "/rewind — 选择最近的输入检查点回退", "/rewind — 選擇最近的輸入檢查點回復"],
    ["/quit — exit", "/quit — 退出", "/quit — 離開"],
    ["Language / 语言 / 語言", "语言 / Language / 語言", "語言 / Language / 语言"],
    ["↑↓ choose | Enter select | Esc cancel", "↑↓ 选择 | Enter 确认 | Esc 取消", "↑↓ 選擇 | Enter 確認 | Esc 取消"],
    ["No user config directory available", "无法确定用户配置目录", "無法確定使用者設定目錄"],
    ["Mode", "模式", "模式"],
    ["Workspace directory", "工作区目录", "工作區目錄"],
    ["User source directory", "用户源目录", "使用者來源目錄"],
    ["Shared source directory", "共享源目录", "共用來源目錄"],
    ["Test tools directory (contains schema_tester.lua)", "测试工具目录（包含 schema_tester.lua）", "測試工具目錄（包含 schema_tester.lua）"],
    ["API Base URL", "API 基础地址", "API 基底網址"],
    ["API (Enter toggles chat-completions / responses)", "API（Enter 切换 chat-completions / responses）", "API（Enter 切換 chat-completions / responses）"],
    ["Continue", "继续", "繼續"],
    ["Create a NEW copied workspace", "创建新的工作区副本", "建立新的工作區副本"],
    ["Open an EXISTING workspace", "打开已有工作区", "開啟現有工作區"],
    ["<no key; local API without authentication>", "<无密钥；用于免认证的本地 API>", "<無金鑰；用於免驗證的本機 API>"],
    ["<choose or enter>", "<选择或输入>", "<選擇或輸入>"],
    ["[ Save API settings ] — Enter", "[ 保存 API 设置 ] — Enter", "[ 儲存 API 設定 ] — Enter"],
    ["[ Use these directories ] — Enter", "[ 使用这些目录 ] — Enter", "[ 使用這些目錄 ] — Enter"],
    ["[ Create workspace ] — Enter", "[ 创建工作区 ] — Enter", "[ 建立工作區 ] — Enter"],
    ["[ Open workbench ] — Enter", "[ 打开工作区 ] — Enter", "[ 開啟工作區 ] — Enter"],
    ["[editing] ", "[编辑中] ", "[編輯中] "],
    ["API settings", "API 设置", "API 設定"],
    ["Rime assistant setup", "Rime 助手设置", "Rime 助理設定"],
    ["Copying / opening… wait for completion", "正在复制/打开…请稍候", "正在複製/開啟…請稍候"],
    ["Directories / schema / provider", "目录 / API 设置", "目錄 / API 設定"],
    ["Sources unchanged. API key is saved locally, never in the workspace.", "不改源文件。API 密钥保存在本机，不写入工作区。", "不改來源檔案。API 金鑰儲存於本機，不寫入工作區。"],
    ["Set user/shared directories. Sources are copied; previous workspaces are kept.", "设置用户/共享目录。使用源文件副本，保留之前的工作区。", "設定使用者/共用目錄。使用來源檔案副本，保留先前的工作區。"],
    ["Choose directory", "选择目录", "選擇目錄"],
    ["[ Use this directory ]", "[ 使用此目录 ]", "[ 使用此目錄 ]"],
    ["Provider name", "供应商名称", "供應商名稱"],
    ["Base URL", "基础地址", "基底網址"],
    ["Key environment variable (optional override)", "密钥环境变量（可覆盖）", "金鑰環境變數（可覆寫）"],
    ["Model IDs (comma separated)", "模型 ID（逗号分隔）", "模型 ID（逗號分隔）"],
    ["API Key (saved locally, masked)", "API 密钥（本机保存，隐藏显示）", "API 金鑰（本機儲存，隱藏顯示）"],
    ["<environment / no session key>", "<使用环境变量 / 无会话密钥>", "<使用環境變數 / 無工作階段金鑰>"],
    ["[ Save provider ] — Enter", "[ 保存供应商 ] — Enter", "[ 儲存供應商 ] — Enter"],
    ["Provider form", "供应商设置", "供應商設定"],
    ["Providers", "供应商", "供應商"],
    ["+ Add provider", "+ 添加供应商", "+ 新增供應商"],
    ["Choose model / provider", "选择模型 / 供应商", "選擇模型 / 供應商"],
    ["Choose model", "选择模型", "選擇模型"],
    ["Use provider / choose model", "使用此供应商 / 选择模型", "使用此供應商 / 選擇模型"],
    ["Edit provider and model IDs", "编辑供应商和模型 ID", "編輯供應商和模型 ID"],
    ["Enter select | Esc back", "Enter 选择 | Esc 返回", "Enter 選擇 | Esc 返回"],
    ["Enter activate | Esc back", "Enter 启用 | Esc 返回", "Enter 啟用 | Esc 返回"],
    ["↑↓ choose | Enter activate | Esc cancel\n/provider to add or edit providers and models", "↑↓ 选择 | Enter 启用 | Esc 取消\n/provider 添加或编辑供应商和模型", "↑↓ 選擇 | Enter 啟用 | Esc 取消\n/provider 新增或編輯供應商和模型"],
    ["↑↓ choose | Enter provider actions | Esc close\nEach provider has independent models and session key", "↑↓ 选择 | Enter 供应商操作 | Esc 关闭\n每个供应商有独立的模型和会话密钥", "↑↓ 選擇 | Enter 供應商操作 | Esc 關閉\n每個供應商有獨立的模型和工作階段金鑰"],
    ["Tab/↑↓ field | type/paste | Ctrl+U clear | select Save + Enter | Ctrl+S save | Esc cancel", "Tab/↑↓ 切换字段 | 输入/粘贴 | Ctrl+U 清空 | 选择保存后 Enter | Ctrl+S 保存 | Esc 取消", "Tab/↑↓ 切換欄位 | 輸入/貼上 | Ctrl+U 清空 | 選擇儲存後 Enter | Ctrl+S 儲存 | Esc 取消"],
    ["No changes to copied resources.", "资源副本没有修改。", "資源副本沒有修改。"],
    ["Unknown command. Type / to open the menu.", "未知命令。输入 / 打开菜单。", "未知指令。輸入 / 開啟選單。"],
    ["API settings updated. Key is saved in local settings.json (not in the workspace).", "API 设置已更新。密钥保存在本机 settings.json，不在工作区中。", "API 設定已更新。金鑰儲存於本機 settings.json，不在工作區中。"],
    ["History, token totals and test cache cleared. Current edits, proposals, acceptance tests and reports kept. Live files unchanged.", "已清空历史、累计 token 统计和测试缓存。保留当前修改、提案、验收测试和报告，真实文件未改动。", "已清空歷史、累計 token 統計和測試快取。保留目前修改、提案、驗收測試和報告，實際檔案未改動。"],
    ["No rewind checkpoint is available. Checkpoints are created for new inputs with a workspace; older messages cannot be reconstructed safely.", "没有可回退的检查点。配置工作区后的新输入会创建检查点，无法安全重建旧消息的状态。", "沒有可回復的檢查點。設定工作區後的新輸入會建立檢查點，無法安全重建舊訊息的狀態。"],
    ["Choose a model with /model, or connect a provider with /provider. Your draft is kept and will return after model selection.", "请用 /model 选择模型，或用 /provider 连接供应商。草稿已保留，选择模型后会恢复。", "請用 /model 選擇模型，或用 /provider 連線供應商。草稿已保留，選擇模型後會還原。"],
    ["Changes applied to work/user only. Original sources are unchanged. Run acceptance tests now?", "修改仅应用到 work/user，原目录未改动。现在运行验收测试？", "修改僅套用至 work/user，原目錄未改動。現在執行驗收測試？"],
    ["apply", "应用", "套用"],
    ["review", "审阅", "檢閱"],
    ["The saved proposal is out of date: the working copy has changed since it was created (it may already have been applied).\nUse /diff to view current changes, or ask for a new proposal. No files were changed.", "已保存的提案已过期：工作副本已在提案生成后变更（也可能已应用）。\n用 /diff 查看当前修改，或请求新提案。未改动任何文件。", "已儲存的提案已過期：工作副本已在提案產生後變更（也可能已套用）。\n用 /diff 查看目前修改，或要求新提案。未改動任何檔案。"],
    ["User/shared working directories are not set. Use /directories to select them; ordinary conversation does not require files.", "尚未设置用户/共享工作目录。请用 /directories 选择；普通对话不需要文件。", "尚未設定使用者/共用工作目錄。請用 /directories 選擇；一般對話不需要檔案。"],
    ["Rewound copied files and conversation. Original input is back in the composer. Live user files were NOT reverted. Rerun /test before /apply-live; if this is the exact import snapshot without suite.json, /apply-live instead offers an explicitly untested snapshot restoration. The previous draft is retained as a checkpoint.", "已回退副本和对话，原输入已放回输入栏。真实用户文件未回退。请先 /test，再 /apply-live；若恢复到没有 suite.json 的完整导入快照，可直接 /apply-live 审阅未经验收测试的快照恢复。回退前的草稿已保留为检查点。", "已回復副本和對話，原輸入已放回輸入欄。實際使用者檔案未回復。請先 /test，再 /apply-live；若還原到沒有 suite.json 的完整匯入快照，可直接 /apply-live 檢閱未經驗收測試的快照還原。回復前的草稿已保留為檢查點。"],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_complete_unique_and_does_not_change_unknown_text() {
        let mut keys = std::collections::HashSet::new();
        for row in CATALOG {
            assert!(keys.insert(row[0]), "duplicate translation: {}", row[0]);
            assert!(row.iter().all(|value| !value.is_empty()));
            assert_eq!(translate(Language::Simplified, row[0]), row[1]);
            assert_eq!(translate(Language::Traditional, row[0]), row[2]);
            assert_eq!(translate(Language::English, row[0]), row[0]);
        }
        for language in Language::ALL {
            assert_eq!(translate(language, "E:\\用户\\Rime"), "E:\\用户\\Rime");
        }
    }

    #[test]
    fn preferences_remain_backward_compatible_and_persist_language() {
        let old: crate::preferences::Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(old.language, Language::English);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for language in Language::ALL {
            let prefs = crate::preferences::Preferences {
                language,
                model: Some("keep-model".into()),
                ..Default::default()
            };
            prefs.save(&path).unwrap();
            let saved = crate::preferences::Preferences::load(&path).unwrap();
            assert_eq!(saved.language, language);
            assert_eq!(saved.model.as_deref(), Some("keep-model"));
        }
    }

    #[test]
    fn selection_cancel_save_failure_and_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert_eq!(save_selection(&path, None).unwrap(), None);
        assert!(!path.exists());
        let prefs = crate::preferences::Preferences {
            model: Some("original-model".into()),
            ..Default::default()
        };
        prefs.save(&path).unwrap();
        for (index, language) in Language::ALL.into_iter().enumerate() {
            assert_eq!(save_selection(&path, Some(index)).unwrap(), Some(language));
            let saved = crate::preferences::Preferences::load(&path).unwrap();
            assert_eq!(saved.language, language);
            assert_eq!(saved.model.as_deref(), Some("original-model"));
        }
        let before = std::fs::read(&path).unwrap();
        assert_eq!(save_selection(&path, None).unwrap(), None);
        assert!(save_selection(&path, Some(99)).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::write(&path, "{malformed}").unwrap();
        assert!(save_selection(&path, Some(0)).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{malformed}");
    }
}
