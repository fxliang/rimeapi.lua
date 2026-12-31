# Rust Rime 方案助手

`rime-assistant` 是随发行包提供的 Rust TUI，也提供等价非交互命令。
采用对话优先的终端交互：持续输入、上下文对话、即时 `/` 命令菜单、按需授权。
复用本仓库的 `schema_tester.lua` 和 skills，不直接链接 librime。

## 快速开始

解压**完整发行包**，在包目录运行（Windows 使用 `./rime-assistant.exe`）：

```sh
./rime-assistant
```

**启动就是对话页，不先填表、不选择方案、不要求创建工作区。**

- 直接输入或粘贴需求（支持多行粘贴），Enter 发送。普通字母都属于输入，
  不再需要 `i/a/r/y/t` 等操作模式或快捷键流水线。
- 支持终端的 bracketed paste；不支持时会尝试把连续到达的多行按键合并为粘贴，
  避免其中的换行触发发送。但终端若逐字缓慢注入，无法可靠区别粘贴和手动按键：
  这种情况下请先按 **Ctrl+P 开启粘贴模式**，再粘贴；此模式下 Enter 只换行，
  **Ctrl+S 才发送**，Ctrl+P 退出。内容超过 16 KB 时会提示，不会自动发送。
- 模型请求进行中按 **Esc** 可取消（包括等待响应、接收流式输出和后续文件读取轮次），
  保留当前输入草稿和已发送的用户消息，不接收取消后的回复或保存新提案；之后可再次发送。
  不会取消验收测试、写回等其他后台操作。取消会中断本机 HTTP 连接，但不能保证服务端立即停止生成或计费。
- 输入区顶部和底部各留一行背景留白，中间显示两行文字，底部另有供应商/模型信息；更长内容随光标在输入区内滚动。
  ←/→ 按完整字符（含中文、组合字符和 emoji）移动，↑/↓ 在折行或多行间移动，
  Home/End 到当前逻辑行首/行尾，Backspace/Delete 删除光标前/后的字符；输入和粘贴均插入光标处。
  空输入时按 ↑ 调出历史输入，单行历史可继续用 ↑/↓ 切换，越过最新一条恢复为空；
  移动编辑光标或修改文字后退出历史浏览，多行历史的 ↑/↓ 用于移动光标。
  历史来自当前工作区恢复的用户消息。
- 输入 `/` 即显示可筛选菜单；上下键选项、Tab 补全、Enter 执行、Esc 收起。
  `/provider` 连接服务、`/model` 切换模型、`/settings` 编辑 API；未选模型时会保留需求草稿。
- 可以先聊通用问题，需要实际文件时用 `/directories` 设置 user/shared 工作目录；
  顶栏始终显示两者，未设置时明确提示。再次执行可修改目录，原草稿保留在原工作区。
  资源复制到 `~/.rime-assistant/workspaces/` 内；导入不要求方案文件，也不要求测试工具已安装。
  界面中的普通 Windows 路径会隐藏 `\\?\` 前缀，网络路径显示为 `\\服务器\共享\...`；
  仅调整显示，文件操作和工作区记录仍保留原始路径，以维持长路径支持。
  测试工具仅在真正执行测试时检查。
- `/workspace` 的目录浏览器用 Enter 打开目录，选择顶部 **[ Use this directory ]**
  再按 Enter 确认；可直接粘贴路径，或 Ctrl+L 编辑位置。所有实际路径为绝对路径，界面缩短显示。
- 助手可多轮查看文件、解释、追问；不是每次回复都强制生成提案和测试用例。
  有修改提案时，diff 直接出现在对话中，会话里的确认卡片提供可点击的 Confirm / Cancel。
  应用副本、执行可信代码测试、写回真实 user 分别授权，正常对话不需要再手动输入命令串。
  输入栏始终用于输入；有草稿时 Enter 发送新消息并取消旧确认，空输入时 Enter 确认、Esc 取消。
- Enter 直接把消息发送给当前 API，不弹发送确认；上下文可包含按需读取的工作区文件。
  只有文件写入、运行代码、清缓存分别授权，不用猜大写确认键。
- 对话、diff、测试结果留在同一消息流，PgUp/PgDn 回看；`/quit` 或空闲时 Ctrl+C 退出。
- TUI 捕获鼠标以支持点击菜单和确认卡片。Windows Terminal 中可按住 **Shift**
  再拖动鼠标选择文字，用 **Ctrl+Shift+C** 复制；其他终端请使用其绕过应用鼠标捕获的选择方式。
  普通拖动由应用接收，不是终端文字选择。
- 助手回复沿用终端背景，用户消息和代码块各有独立底色；YAML、JSON、Lua 和 diff
  提供轻量词法高亮（键、字符串、数字、注释及增删行），不执行代码。
  遵循终端的 `NO_COLOR` 设置：非空时不输出颜色。
- 助手回复按 Markdown 显示标题、粗体、斜体、删除线、行内代码、引用、列表、分隔线和表格。
  链接文字带下划线；表格按终端宽度换行，空间不足时按行逐列显示。字体效果取决于终端支持。
  用户消息正文保留 Markdown 标记，历史记录仍保存原文。
- 测试日志、差异预览等命令结果使用浅一些的灰色底色，保留 diff 增删行的颜色。
- 新消息会保存工作副本检查点。点击用户消息标题的 **actions / rewind** 打开菜单，
  选择回到该输入之前，再确认后恢复当时副本及 suite/proposal、移除后续对话，原输入放回输入栏。
  `/rewind` 是最近可回撤输入的键盘入口。回撤不修改真实 user/shared，不撤销之前的真实写回；
   会使验收报告失效，通常必须重新测试；若恢复到没有 `suite.json` 的完整导入快照，可用
   `/apply-live` 审阅并确认“未经验收测试的快照恢复”。回撤前的副本另存检查点；旧版消息没有检查点时不猜测恢复状态。

配置在创建/打开工作区或保存 API 设置后写入各平台统一的
`~/.rime-assistant/settings.json`，Windows 的 `~` 对应 `%USERPROFILE%`。
首次导入默认使用 `~/.rime-assistant/workspaces/default/`；该目录已存在时，
再次 `/directories` 会在 `workspaces/rime-task-<时间戳>/` 创建独立任务，保留原工作区。
即使旧工作空间或它的父目录已被删除，也会在新位置建立副本，无需重建应用目录下的 `.rime-assistant`。
`--workspace` 可指定其他位置，TUI 默认恢复上次工作空间；旧工作空间继续原地使用，不自动搬迁。
新配置不存在时仍读取旧系统配置目录中的 `rime-assistant/settings.json`
（Linux 为 `${XDG_CONFIG_HOME:-$HOME/.config}` 下，macOS 为 `~/Library/Application Support` 下，
Windows 为 `%APPDATA%` 下），后续保存到新位置，保留旧文件。
API Key 保存在这个本地用户配置文件中，
不会写入工作区、对话、提案、报告或导出；请按需要设置该文件的权限。
下次裸启动直接恢复上次工作区及其 `conversation.json` 对话记录，无需再选 Open。
尚未导入资源时的临时对话只在内存中。所有操作不需要功能键。

底层仍保留自动化调用接口供测试构建使用；正常用户不需要 CLI 参数或环境变量：

```sh
./rime-assistant --workspace ../my-rime-task init \
  --user /path/to/rime/user --shared /path/to/rime/shared

export OPENAI_API_KEY='your-key'
export RIME_AI_MODEL='your-model'
# 可选：兼容 API 根地址，包含 /v1，不含 /chat/completions
export RIME_AI_BASE_URL='https://your-provider.example/v1'

./rime-assistant --workspace ../my-rime-task tui
```

显式 `--workspace` 指向已初始化目录时直接恢复该工作区的对话。
工作区不绑定方案，`init` 不接受 `--schema`；实际测试目标由 `suite.json`
的 `schema_id` 决定。
TUI 的 API 配置优先级为：显式命令行/环境变量 → 已保存的默认值 → 内置默认值；
当前会话输入的 Key 优先于 `--api-key-env`（默认 `OPENAI_API_KEY`），可清空 Key
以使用无鉴权本地服务。CLI `ai` 继续使用显式参数/环境变量，不读取 GUI 默认值。

PowerShell 设置环境变量用 `$env:OPENAI_API_KEY = 'your-key'` 等。
本地服务可使用 `http://127.0.0.1:PORT/v1`，无密钥时不发送 Authorization；
其他地址必须是 HTTPS。服务需支持非流式 Chat Completions 和
`response_format: {"type":"json_object"}`。

继续描述问题即可带上最近对话、当前 suite 和测试日志，用于下一轮解释或修复。
工作区、提案、suite、报告和对话持久化；对话保留最近最多 64 条、总计 256 KiB，
发给模型的历史最多 32 条、96 KiB；API 配置和密钥不进入对话记录，密钥只进入本地 settings.json。
每轮还会提供副本相对导入时初始快照的实际增删改及受限 diff，不依赖模型从聊天记录猜测
修改状态；超出历史预算时会明确告知模型有消息被省略。模型可按需读取 `baseline/user/...`
和 `baseline/shared/...` 对比原文，但修改已有文件前仍必须重新读取当前完整文件。
差异上下文最多列出 200 个路径，路径列表约 16 KiB、diff 总计 32 KiB；二进制、大文件
或超出预算的预览会明确标记不可用。这里的初始快照仅代表导入时状态，不是原始发行版，
也不能证明更改已写回实际使用目录。

## CLI 与外部编码助手

### 命令弹窗与多供应商

对话输入 `/` 即显示菜单，继续输入会筛选，也可输入完整指令再 Enter。
命令用于打开交互操作，不需在命令后填写长参数：

- `/provider`（`/providers`）：弹出供应商列表，选择 `+ Add provider` 填表。
  每供应商有唯一名称、Base URL、Key 环境变量名、**多个模型 ID**（逗号分隔）、
  掩码会话 Key。Tab 切换字段，Ctrl+U 清空，选中 Save 按钮按 Enter 或 Ctrl+S 保存，Esc 取消。
  已有供应商可编辑或选择其模型启用；添加本身不立即切换。
- `/model`（`/models`）：从所有供应商的模型中选择并切换；同名模型通过
  `供应商 / 模型` 区分。供应商、模型列表和当前选择会记住。
- `/settings`：当前 API 的快速设置表单。
- `/language`：在 **简体中文 / 繁體中文 / English** 中选择界面语言，↑↓ 选择、Enter 保存，
  Esc 取消；保存后立即生效，重启后沿用。未设置时保持 English。语言保存在本机
  `settings.json` 的 `language` 字段（`zh-CN` / `zh-TW` / `en`），不随工作区导出。
  覆盖菜单、设置表单、确认按钮和主要操作提示；命令名、路径、模型 ID、文件内容、
  已有对话和模型回复不翻译，底层工具日志及部分技术诊断保留原文。此设置不控制模型回复语言。
- `/workspace`：按需导入资源或打开其他工作区，不选择方案。
- `/directories`：设置/修改 user 目录与 shared 目录，自动建立隐藏工作副本；不覆盖之前的草稿。
  顶部仅显示两行目录：User 与 Shared 各占一行，长路径保留末尾；完整路径可在目录设置中查看。
- `/review`、`/apply`、`/diff`、`/test`、`/export`：手动检查、
  应用、测试与导出。日常需求直接发送即可；显式命令不能绕过授权。
- `/try`：确认运行可信 Lua/插件后，在现有 assistant 上层打开浮动控制台，
  通过嵌入式终端调用 runtime 中的 `rime_api_console.lua <user> <log> <shared>`，
  Windows 使用 ConPTY（需 Windows 10 1809 或更新版本），Unix 使用 PTY。
  使用当前 `work/user`、`work/shared` 的临时副本，不需要 `suite.json`；尚未 `/apply`
  的提案不会自动应用。保留原生 readline 的自动提示、Tab 补全菜单、候选说明、
  ↑↓ 历史及输入编辑；Enter 接受补全或发送，Esc 收起补全菜单，PgUp/PgDn 操作补全/历史。
  `Shift+PgUp/PgDn` 或滚轮回看终端输出。窗口尺寸变化会同步给子终端，内容保留内边距。
  `exit` 正常结束；`Ctrl+]` 强制关闭浮窗并返回对话，不退出 assistant。
  Ctrl+C、Ctrl+D、Ctrl+Z 等按键交给原控制台处理；不再被助手作为全局操作拦截。
  正常结束、进程出错和关闭浮窗都会回收子进程并删除本次 `runs/try-*` 临时目录，
  出错信息保留在对话中。不会修改工作副本、真实目录或验收报告，也不算 `/test` 通过。
  终端输出在浮窗内解析显示，子进程的光标与颜色不会直接写入外层 TUI。
  原生 readline 未启用 bracketed paste 时，粘贴中的换行会转换为空格，避免意外执行命令。
  独立脚本也支持 `--stdio` 供管道客户端使用；该模式不启用 readline，
  assistant 的 `/try` 使用完整交互模式。
  与验收测试一样，这只是目录隔离，不是系统沙箱，Lua/插件仍有本机权限。
  Windows 下，Rust 在启动控制台和 `schema_tester.lua` 前统一将盘符/UNC 的 `\\?\`
  路径转成普通绝对路径（包括解释器、脚本、工作目录、user/log/shared 和 runtime 搜索路径），
  避免 Lua 模块搜索、glog 日志和 LevelDB 词库不兼容；工作区内部记录仍保留完整路径。
- 长 diff、日志和模型回复按终端显示行数默认折叠。点击消息标题可独立展开/收起；`Ctrl+O` 切换当前可见的最后一条长消息（没有可见标题时切换最新长消息），`/fold` 切换最新长消息，不影响其他消息。展开时保留标题位置，避免阅读位置跳动。
  仅用户消息左侧显示通高彩色竖条，贯穿标题、正文、代码块及折叠摘要；展开标志位于竖条之后。
  AI 回复不显示竖条，展开标志直接位于标题前。
  用户消息使用暖琥珀色，AI 回复使用冷青蓝色，消息间保留空行。
- AI 工作时在对话区显示动态旋转符号，输入区保持可编辑并显示光标；中文、emoji 和换行按终端单元格定位。
- 输入区固定为顶部一行背景留白、两行文字、一行当前 provider / 模型和底部一行背景留白，仅使用底色，不画线框；长输入在两行内滚动。
  Enter 发送，Alt+Enter 换行（支持上报修饰键的终端也可用 Shift+Enter），也支持粘贴多行文字。
  下方独立一行使用终端默认背景、浅色文字显示本次运行累计的 token 用量、缓存、推理 token、调用次数，
  以及最近一次成功请求的 token 用量与耗时；不显示或估算费用。每次请求用量包含该次输入触发的全部文件读取轮次。
  缺失字段显示 `—`；多轮中任一轮缺少某字段，该字段的累计也显示 `—`。`/clear` 会重置累计统计。
- `/apply-live`：验收通过后，将 `work/user` 的变化写回原始 user 目录；显示目标路径并单独确认，
  不会自动执行。此步骤检查当前副本差异与对应的通过报告，不再校验生成副本前的旧提案；
  `/apply` 成功后旧提案过期是正常的，不应阻止写回。预览和失败均不会表示已写回；
  只有明确显示 `Applied … to live user directory: …` 才表示写回操作成功。
  写回比较实际 user 目录与当前副本，而非导入基线；即使 `/diff` 为零，也能将此前写回的设置撤回。
   rewind 只撤回副本，之后需重新 `/test`，再确认 `/apply-live`；无需重新导入目录。
   唯一例外：回撤到尚无 `suite.json` 的完整导入快照时，允许直接 `/apply-live`，明确标注
   此为未经验收测试的快照恢复，而非测试通过。后续修改副本或新增 suite 后不适用此例外；
   仍需审阅实际目录到副本的差异并单独确认，不自动写回，也不改动 shared 或未跟踪文件。
  确认绑定预览时的实际文件与副本状态，任一状态变化都会拒绝旧确认，必须重新审阅。
- `/clear`：确认后清空对话、↑↓ 输入历史、累计 token 统计、rewind 检查点和临时测试运行副本；
  保留当前配置修改、原始快照、提案、验收规则和报告，不改动真实用户目录。
  清理后不能再回退到之前的对话步骤；Esc 可取消。尚未配置工作区时只清理当前对话。
- `/clean-cache`：确认后仅清除测试运行副本，不会清空对话或工作区；CLI 为
   `rime-assistant --workspace /absolute/workspace clean-cache --yes`。
- Linux/Unix 下 `Ctrl+Z` 挂起到 shell 后台，执行 `fg` 返回；挂起前恢复终端，返回后重绘并保留输入。
  目录、provider、模型和设置弹窗中也支持；需从支持作业控制的交互 shell 启动。

配置保存在用户设置文件的 `providers` / `selected_provider` 中，不进入工作区/导出；
每供应商最多 64 个模型，总共最多 32 个供应商。旧单一 API 配置仍可读取，
首次打开管理器会将当前配置列为 `Current API`。CLI/env 行为不变。

API Key 按供应商保存在本地配置中，切换供应商会使用各自的 Key。
环境变量仍可作为覆盖项；如果设置了对应环境变量，它优先于 JSON 中保存的 Key。
`/model` 和 `/provider` 激活模型时会自动加载目标供应商已保存的 Key，重启后仍有效；
无保存 Key 时才回退到该供应商、地址和 Key 变量均匹配的进程内缓存。
切换到未配置 Key 的供应商不会沿用上一供应商的 Key。环境变量只在发请求时读取，
不会写回本地设置或显示在表单中。
建议不同供应商使用不同变量，如 `PROVIDER_A_KEY` / `PROVIDER_B_KEY`。
修改供应商地址不会自动把旧 session Key 用于新地址，除非在表单重新输入。

### 选择 API 接口

支持 **Chat Completions**（默认，`/chat/completions`）和 **Responses**（`/responses`）。
在 `/settings` 中选中 `API`，按 Enter 切换，然后保存。Base URL 都填写到 `/v1`
等服务商提供的基础路径，不附加接口后缀。

```sh
./rime-assistant tui --api responses
RIME_AI_API=responses ./rime-assistant
./rime-assistant --workspace ../my-rime-task ai --api responses --model MODEL --request '说明配置'
```

TUI 优先级为 CLI > 环境变量 > 本地 `api` 设置 > 默认接口；非交互 `ai` 使用 CLI/env
或默认值。接口设置全局生效，不按供应商区分。Responses 使用 `stream: true` 的 SSE 传输、
`store: false` 和 JSON 模式，兼容只接受流式请求的网关；也兼容网关直接返回 JSON。
多轮历史及按需读取文件沿用原有流程。收到 `response.completed` 后才展示完整回复，
目前不逐字刷新；仅提取助手的 `output_text`，不保存推理内容。
流被截断、超过输出限制、未完成、拒绝或失败时不生成提案。
服务商须支持所选接口和 JSON 模式，程序不会自动回退到另一接口。

HTTP 错误会显示实际请求 URL、当前接口及是否发送认证（不显示 Key）。
Base URL 按原样拼接接口后缀，**不会自动补 `/v1`**；例如 `https://host` 配合 Responses
会请求 `https://host/responses`，而不是 `https://host/v1/responses`。应以服务商文档为准。
400/422 不足以断定认证错误，也可能是接口、模型或 JSON 模式参数不兼容。
程序只从服务端错误中识别已知参数并输出固定诊断提示，不展示可能回显 Key 或提示词的原始错误。

### 自定义 HTTP User-Agent

`/settings` 的 `User-Agent` 字段可填写 API 网关要求的客户端标识，例如
服务商文档要求的完整 `客户端/版本` 字符串；程序按原样发送，不会自动补 `/版本`，
不会猜测官方客户端版本或添加其他身份请求头。留空恢复默认 `rime-assistant/版本号`。
此设置全局生效，不按供应商区分，只保存于本地设置文件，不进入工作区或导出。

```sh
./rime-assistant tui --user-agent 'opencode'
RIME_AI_USER_AGENT='pi' ./rime-assistant
./rime-assistant --workspace ../my-rime-task ai --user-agent 'codex' --model MODEL --request '说明配置'
```

TUI 优先级：`--user-agent` > `RIME_AI_USER_AGENT` > 本地 `user_agent` 设置 > 默认值。
非交互 `ai` 命令使用 CLI/env 或默认值。仅修改 UA 不会改变 API 协议、模型身份或认证方式，
也不保证服务端接受请求；仍须使用获授权的 API 和有效凭据。值限 512 字节可打印 ASCII，
禁止换行和请求头注入。

```sh
./rime-assistant --workspace ../my-rime-task ai \
  --request '修改翻页键，保留正常拼音输入并增加回归测试' \
  --skill ./skills/rime-workflow/SKILL.md
./rime-assistant --workspace ../my-rime-task review
./rime-assistant --workspace ../my-rime-task apply
./rime-assistant --workspace ../my-rime-task test --trust-code
./rime-assistant --workspace ../my-rime-task diff
./rime-assistant --workspace ../my-rime-task export --output ../accepted-task
```

- `--runtime /path/to/package`：包含解释器、动态库、skills 和测试器的目录；
  默认先找可执行文件旁，再找当前目录。
- `--lua /absolute/path/to/luajit`：其他兼容解释器，需为文件路径而非 PATH 命令名。
- `--timeout 120`：每次测试秒数（1–600）。
- `--model`、`--base-url` 可替代对应环境变量；`--skill` 可重复指定。
- 内置 AI 先提供 runtime 下的 `rime-assistant`、`rime-workflow`、`rime-schema`、
  `rime-gears`、`rime-spelling-algebra`、`rime-lua`、`rime-schema-edit`、`schema-tester`
  的名称/简介目录，从 `skills/` 和源码布局 `agent-skills/skills/` 查找，同名项去重。
  正文不会默认注入；模型通过 `{"read":["skills/名称/SKILL.md"]}` 按需加载，普通聊天无需读取。
  正文只在当前输入的后续轮次保留，不会递归加载引用，安全约束仍由固定协议执行。
  其他技能可通过 `--skill` 加入目录，同样按需传递正文。runtime 可能由已保存配置或 `--runtime` 指定，
  因此不一定等于启动时所在目录。
- 在其他工具中加载 [rime-assistant skill](../skills/rime-assistant/SKILL.md)，
  给出 user/shared 来源、工作区和 runtime 路径。外部 agent 可直接
  改 `work/user` 和 `suite.json` 后调用 `test`，不需要内置 AI API 或 proposal。
  TUI 与 CLI 共用工作区锁，外部 CLI 操作前须退出 TUI。

## 工作区与验收格式

```text
workspace.json       格式版本、源路径、最初快照 SHA-256（不绑定方案）
baseline/user/       最初用户资源（不可修改）
baseline/shared/     最初共享资源（不可修改）
work/user/           持久化修改区
work/shared/         只读共享副本
WORKSPACE.md         外部 agent 入口说明
conversation.json    当前工作区的对话（不随验收结果导出）
request.txt          最近一次成功生成提案的需求
proposal.json        结构化提案
suite.json           当前验收标准
runs/                每次测试的独立副本、suite.lua 和部署输出
reports/             JSON 报告、stdout/stderr、Rime 日志
```

源快照排除 `build/`、`.git/`、`log/`、`logs/`、`*.log`、`*.userdb`、
`*.userdb.txt`，不带入旧部署结果和学习记录。被保留资源中的符号链接、特殊文件
会直接报错而非悄悄省略；请先物化所需资源到独立目录。
显式工作区/导出路径的父目录须已存在，目标须是新目录，且不能与源目录重叠；
默认隐藏工作区的父目录由程序自动建立。旧工作区仍可打开，不自动迁移或删除。
缺词典、Lua、OpenCC 等依赖时应补全源后新建工作区，不能用空文件代替。

`suite.json` 示例：

```json
{
  "schema_id": "luna_pinyin",
  "cases": [{
    "name": "保留普通输入与默认中文模式",
    "send": "a",
    "assertions": [
      {"kind": "candidate_contains", "text": "啊"},
      {"kind": "ascii_mode", "value": false}
    ]
  }]
}
```

每例可指定 `options: {"ascii_mode": false}`；验证默认行为时不要强制设置。
断言类型：`candidate`（`index` 从 1 开始、`text`）、`candidate_contains`
（当前页有文本完全相等的候选）、`candidate_count`（`value`：当前页候选数，0–100，
不是所有候选的总数）、`page_size`（`value`：运行时每页大小，1–100）、`commit`（`text`）、`preedit`（`text`）、
`ascii_mode`（`value`）。`send` 使用 Rime 按键序列，如 `nihao{space}`。
修改每页候选数时，应使用能打开候选菜单的已核实输入断言 `page_size`；只有确定候选充足时，
才断言 `candidate_count`。不要用预编辑文本代替分页检查，也不要提交“待补充”等占位预期。
用户指出测试有误时，可依据来源修正测试，但要解释原因并保留无关回归项，不可仅为通过而降低标准。
每套 1–64 例，每例 1–32 条断言；用例独立、执行顺序不保证。
期望必须来自用户需求、词典或实际基线，不要猜候选排名。
不接受任意 Lua 测试程序；更复杂的 API 测试仍可直接使用现有测试器，但不能
用其结果替代此工作台的验收状态。

测试会将 `work/` 复制到全新 `runs/` 子目录，
生成安全转义的 Lua 配置，调用 runtime 中的测试器。清理 userdb 等操作只作用于
运行副本，不会在 `work/user` 混入部署输出。失败、超时、日志超限返回非零。
报告绑定文件 revision 和 suite hash；修改资源或标准后旧 PASS 不能用于导出，
基线 PASS 也不能作为草稿验收。

导出含原始快照、修改后资源、suite、提案（如有）、diff 和报告，不复制庞大的
`runs/`；导出目录可用 `--workspace` 再打开并重新部署测试。导出不是安装，
**不会写回真实输入法目录**；由用户审阅后另行应用所需持久化文件。

## 安全、隐私和当前限制

- **文件隔离不是 OS 安全沙箱。** Lua/插件以当前用户权限执行，可能访问网络和其他
  文件。需要安全边界时请在外部容器/虚拟机运行。超时只终止直接测试进程，不保证
  清理恶意子进程。只运行可信方案和插件。
- TUI Enter 发送、CLI `ai` 即提交请求：需求、目录列表、skill 名称/简介、
  既有 suite 和最近日志会发给指定服务。源文件和 skill 正文仅在模型请求后传递，
  额外 skill 同样只允许读取目录中的指定文件，不递归读取引用。发送前移除敏感数据。
  模型响应只消费普通 content，不保存推理字段。
- 密钥从 `--api-key-env` 指定的环境变量读取，默认 `OPENAI_API_KEY`，不写工作区。
  manifest 含源绝对路径，分享前检查隐私和方案/词典的再分发许可。
- AI 最多 12 轮上下文请求，每轮 8 文件，每文件 32 KiB、总内容 128 KiB（含 skill 正文）；目录前
  2000 项，skill 目录最多 64 项/32 KiB，正文总预算 96 KiB，单响应 2 MiB。大词典/二进制不会完整上传。
  AI 仅新增/替换 user 下 UTF-8 小文件，不支持删除、改共享目录、任意工具调用、
  无人值守修复。复杂工作可交给操作受信任副本的外部 agent。
- 文件扫描上限 50,000 项；单次复制单文件 512 MiB、总计 2 GiB。测试输出约
  8 MiB 超限会中止。可用 `/clean-cache` 清理运行副本；快照和报告需自行归档。
- 路径检查和锁用于防误操作，不防同用户恶意并发写入、硬链接或伪造报告。
  提案先校验所有 hash 再写入；I/O 错误可能留部分修改，需检查 diff 并重新生成。
- suite 只验证明确列出的行为，不代表所有模式、平台和前端 UI 都通过。

## 开发与断点续作

```sh
cargo test --locked --manifest-path rust/rime-assistant/Cargo.toml
cargo clippy --locked --manifest-path rust/rime-assistant/Cargo.toml --all-targets -- -D warnings
sh scripts/build-rime-assistant.sh
python3 tests/rime_assistant_smoke.py
python3 tests/rime_assistant_tui.py    # Unix PTY 工作台交互冒烟
python3 tests/rime_assistant_setup.py  # 无参数启动、目录选择、Key 掩码与断点恢复
python3 tests/rime_assistant_providers.py # 命令弹窗、多供应商/模型与恢复
python3 tests/rime_assistant_chat.py  # Enter 直接发送、多轮对话、上下文、无工作区聊天
python3 tests/rime_assistant_console.py ./rime-assistant # 浮窗 PTY、补全、历史与清理
python3 tests/rime_api_console_stdio.py # 真实 runtime 管道模式
python3 tests/rime_assistant_package.py <发行归档路径> # 解包后的真实运行
```

Windows：`pwsh scripts/build-rime-assistant.ps1 -Architecture x64`（或 `x86`）。
构建需要 Rust/C 工具链，不需 librime 头文件；真实验收需要完整 runtime。
现有 xmake 发版任务构建、测试并打包此二进制，包含 runtime、docs/skills，
上传前会解包到临时目录，换工作目录执行真实验收和控制台测试。
`portable-pty 0.9.0` 的源码保存在 `rust/rime-assistant/vendor/portable-pty/`，
仅修正 ConPTY 函数指针的 Windows system 调用约定，避免 x86 运行时崩溃；
上游 MIT 许可随归档以 `portable-pty.LICENSE.md` 分发。
