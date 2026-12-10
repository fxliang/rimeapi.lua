# rimeplum：在 Lua 中复用 rime-plum 配方管理

`rimeplum` 是 [`rime-plum`](https://github.com/lotem/rime-cli) 的 Lua 绑定。它保留 Rust 实现中的配方解析、名录、依赖展开、Git 同步、文件安装与部署逻辑，只在外面增加一层薄绑定，供 Lua 5.4 与 LuaJIT 调用。

它与 `rimeapi` 的分工：

| 模块 | 职责 |
| --- | --- |
| `rimeplum` | 配方、依赖、仓库缓存、文件安装、目标部署 |
| `rimeapi` | librime 引擎、配置补丁、方案选择、构建与输入测试 |

`rimeplum` 默认不启用 `librime` 功能，不会创建或管理引擎实例。配方计划中的引擎动作会原样返回给 Lua，由 Lua 交给 `rimeapi` 执行。

## 构建

需要 Rust 工具链（Cargo）以及已初始化的 `rime-cli` submodule：

```text
dev/
  rimeapi.lua/
    rust/rime-cli/crates/rime-plum/
```

绑定 crate 位于 `rust/rimeplum`，通过相对路径依赖 `rust/rime-cli` submodule 中的 `rime-plum` crate。克隆本仓库后运行 `git submodule update --init --recursive` 初始化依赖。

推荐使用构建脚本，一次生成 Lua 5.4 与 LuaJIT 两个模块：

```sh
sh scripts/build-rimeplum.sh
```

默认生成 release 版本；调试构建可设置 `RIMEPLUM_PROFILE=debug`。产物：

```text
rimeplum_lua.so      # Lua 5.4（macOS/Windows 扩展名不同）
rimeplum_luajit.so   # LuaJIT
```

Windows 使用 `scripts/build-rimeplum.ps1 -Architecture x64|x86`，分别为 Lua 5.4 和 LuaJIT 生成 `rimeplum_lua.dll`、`rimeplum_luajit.dll`。LuaJIT 源码固定为 `LuaJIT` 子模块记录的 commit；脚本会调用 `msvcbuild.bat static` 构建 LuaJIT 静态库与独立解释器，再构建绑定模块。需从匹配架构的 Visual Studio Developer PowerShell 运行。两个模块分别静态链接 Lua 5.4 和 LuaJIT 的 Lua API，不依赖 `lua54.dll` / `lua51.dll`；`luajit.exe` 也静态链接 LuaJIT，无需 `lua51.dll`。宿主仍须使用匹配的 Lua 版本和 ABI。运行 CLI 时直接调用 `lua.exe rime-cli.lua` 或 `luajit.exe rime-cli.lua`。

CMake 用户可开启：

```sh
cmake -DRIMEAPI_BUILD_RIMEPLUM=ON ...
```

注意：Linux/macOS 上 `rimeplum` 模块从宿主 Lua 解析 Lua API 符号，本项目自带的 `lua` 可执行文件已导出这些符号。Windows 上 Lua API 静态链接在各自模块中，避免要求外部宿主提供 Lua DLL；仍需使用 ABI 兼容的 Lua 版本。

## 加载

`rimeplum.lua` 会根据当前运行时自动选择原生模块：

```lua
local plum = require('rimeplum')
```

如在同一目录直接测试，请确保 `LUA_CPATH` 包含当前目录，例如：

```sh
LUA_CPATH='./?.so' lua5.4 tests/rimeplum_test.lua
LUA_CPATH='./?.so' luajit tests/rimeplum_test.lua
```

`rimeplum.lua` 按平台优先顺序搜索（Windows 先找 `dll`，macOS 先找 `dylib`，其余先找 `so`）的原生模块，然后使用原有的 `package.cpath`，因此模块放在脚本旁边时无需额外设置 `LUA_CPATH`。

## 数据模型

默认工作区为 `~/.rime`，沿用上游四场地布局：

```text
<workspace>/pkg     配方仓库缓存
<workspace>/src     编译期源码
<workspace>/stage   运行时资源与构建产物
<workspace>/target  默认部署目标
```

多数函数接受同一个选项表：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `workspace` | string | 工作区根目录，默认 `~/.rime` |
| `download_dir` / `source_dir` / `staging_dir` / `target_dir` | string | 覆盖对应场地 |
| `profile` | string | 使用 `<workspace>/config.toml` 中的配置档；未指定时尝试 `default` |
| `frontend` | string | 前端名称，用于解析部署目标 |
| `local_dir` | string | 本地配方目录，优先解析其中 `<name>.recipe.toml` 与 `catalog.toml` |
| `no_download` | boolean | 禁止联网同步 |
| `dry_run` | boolean | 只展开计划，不下载、不安装 |
| `progress` | boolean | 把下载进度实时写到 stderr；默认关闭 |
| `host` / `proxy` / `token` | string | Git 域名、代理与令牌 |
| `catalog` | userdata | 复用 `catalog()` 的 `handle` 或 `select_recipes()` 的 `catalog` 名录快照 |

`options.catalog` 适用于 `catalog`、`select_recipes`、`resolve`、`download`、`install`、`apply`。传入后复用已加载的完整名录，不重新加载或合并名录来源；仍会读取工作区配置并解析场地，配方展开与仓库同步仍遵循本次选项。句柄是不透明 userdata，不能用 `entries` 数组代替；筛选结果不会缩小快照本身。

## API

### `plum.parse_recipe(text)`

解析 `owner/repo[@version]`，返回：

```lua
{ owner = "rime", name = "plum", version = "main", text = "rime/plum@main" }
```

非法输入会抛出 Lua 错误。

### `plum.parse_param_token(token)`

识别 `key=value` 配方参数词元，成功返回 `key, value`，否则返回 `nil, nil`。按第一个 `=` 分隔；键必须为非空参数标识符，可含 ASCII 字母、数字、下划线、连字符及 U+4E00 至 U+9FFF 汉字，不能含路径分隔符或冒号。

### `plum.parse_install_args(tokens, cwd)`

将字符串数组解析为有序配方步骤，可直接用作 `options.recipes`。`cwd` 可省略，默认使用进程的实际当前目录；显式路径支持家目录展开，不改变进程当前目录。

```lua
local recipes = plum.parse_install_args({ ":octagram", "schema=luna_pinyin" })
-- { { recipe = ":octagram", params = { schema = "luna_pinyin" } } }
```

`key=value` 归属于前一个配方。空数组或全部为参数赋值时，只有 `cwd/recipe.toml` 存在才自动使用 `"."` 配方，否则报错；该目录参数用于此项检查，不会将返回的 `"."` 改写成绝对路径。参数先于目标配方、同一配方重复赋值或空白配方引用也会报错。

### `plum.default_workspace()`

返回默认工作区路径字符串。

### `plum.current_dir()`

返回进程实际当前目录的 UTF-8 路径字符串。读取失败或路径不是有效 UTF-8 时抛出错误。

### `plum.mkdir(path)`

展开家目录后递归创建目录及缺失的父目录；目录已存在也返回 `true`。文件系统错误以 Lua 错误抛出。

### `plum.remove(path, recursive)`

展开家目录后删除文件、符号链接或目录。成功返回 `true`，路径不存在返回 `false`；其他错误会抛出。`recursive` 默认 `false`，此时只能删除空目录；设为 `true` 可递归删除目录。符号链接只删除链接本身，不跟随到目标。

拒绝空白路径，并对实际目录检查规范化路径，拒绝删除根目录、当前目录及其祖先。

### `plum.tempdir(prefix)`

在系统临时目录中创建唯一目录，返回 UTF-8 路径字符串。前缀默认 `"rimeplum-"`，不能包含 `/`、`\\` 或 NUL。目录不会在 Lua GC 或函数返回时自动删除，调用方负责用 `plum.remove(path, true)` 清理。创建失败或路径不是有效 UTF-8 时抛出错误。

### `plum.init_logging(filter)`

初始化 Rust `log` 输出，转发上游 `rime_plum` 的 `info`/`debug` 消息。`filter` 省略时依次尝试
`RUST_LOG` 与 `warn,rime=info,rime_plum=info`。已初始化过日志时静默跳过。

### `plum.catalog(options)`

未传入 `options.catalog` 时加载内置名录，叠加工作区配置与 `local_dir/catalog.toml`；否则复用快照。返回：

```lua
{
  entries = {
    {
      id = "preset",
      reference = ":preset",
      category = "set",          -- set | configurable | package
      category_name = "配方集",
      name = "預設基礎配方集",
      summary = "...",
      description = "...",        -- 可选
      source = "...",             -- 可选仓库地址
      dependencies = { ... },     -- 字符串或 { recipe, params }
      params = { ... },           -- 预填参数
      param_order = { "schema" }, -- 参数声明顺序
      param_defs = {              -- 参数定义
        schema = {
          required = true,
          default = nil,
          values = {},
          description = "目標輸入方案標識",
        },
      },
      pending_params = false,
    },
  },
  handle = ...,                 -- 不透明名录快照 userdata
  progress = { ... },
}
```

`options.filter` 可为字符串或字符串数组，语义与上游名录筛选一致。

### `plum.select_recipes(options)`

复用 Rust `rime-cli` 的交互选择器。`options.filter` 接受字符串或字符串数组，`options.action` 为提示中的动作说明，默认 `"install"`。返回 `{ recipes = { ... }, catalog = ... }`，分别是选中的配方步骤和名录快照句柄；取消选择返回空 `recipes`，没有匹配候选则抛出错误。

- stdin 为 TTY 且 stderr 被 Rust `console::Term` 识别为终端时，使用方向键多选菜单：上下移动、空格勾选、`/` 筛选、`a` 全选/反选、回车确认、`q`/Esc 取消，并继续收集配方参数。
- 否则从 stdin 读取编号文本，在 stderr 显示提示。支持编号、区间（如 `1-3`）、空格或逗号分隔的选择以及配方名；选择阶段输入空行、`q` 或 EOF 表示取消。参数阶段会应用默认值并校验必填项与枚举值，EOF 时缺少必填参数会报错。

将返回的快照传给后续操作，可确保选择和展开使用同一份名录：

```lua
local options = { no_download = true }
local selected = plum.select_recipes(options)
if #selected.recipes > 0 then
  options.recipes = selected.recipes
  options.catalog = selected.catalog
  options.dry_run = true
  local plan = plum.resolve(options)
end
```

### `plum.resolve(options)`

`options.recipes` 为配方步骤数组。元素可以是字符串（如 `"rime/rime-luna-pinyin"`、`":preset"`、`"."`），也可以是带参数的表：

```lua
{ recipe = "octagram", params = { schema = "luna_pinyin" } }
```

返回展开后的计划与下载进度：

```lua
{
  actions = {
    { kind = "install", source = "rime/rime-prelude", rules = nil },
    { kind = "add", schemas = { "luna_pinyin" } },
    { kind = "patch", config = "luna_pinyin", key = "__include", value = "..." },
    { kind = "select", schema = "luna_pinyin" },
  },
  progress = { ... },
}
```

除 `dry_run` 或 `no_download` 外，展开过程中会同步所需仓库。`install` 动作的 `source_kind` 为 `recipe`（远程配方包）或 `local`（本地目录）。

### `plum.download(options)`

与 `resolve` 相同的返回结构，会忽略 `dry_run` 以同步仓库，但仍遵守 `no_download`；只返回计划，不安装文件。

### `plum.install(options)`

展开并安装计划中的文件动作，返回：

```lua
{
  updated_files = 12,
  actions = { ... },          -- 完整计划
  progress = { ... },
  pending = { ... },          -- 未执行的引擎动作
}
```

安全边界：

- 若计划包含 `add` / `patch` / `select`，默认在写入任何文件前抛出错误，避免只完成一半。
- 传入 `defer_engine_actions = true` 时，只安装文件动作，并把引擎动作放入 `pending`，由 Lua 通过 `rimeapi` 执行。
- `dry_run = true` 时不做任何写入。

### `plum.apply(options)`

按计划顺序执行安装，并在遇到引擎动作时同步调用 `options.on_engine_action(action)`，适合需要保持 `install` / `add` / `patch` / `select` 原始顺序的完整安装流程：

```lua
local result = plum.apply({
  workspace = "/tmp/rime-ws",
  recipes = { ":octagram schema=luna_pinyin" },
  on_engine_action = function(action)
    if action.kind == "patch" then
      -- 交给 rimeapi 执行
    end
  end,
})
```

若计划含引擎动作却没有提供回调，会在写入文件前报错。返回：

```lua
{
  updated_files = 3,
  installed_recipes = 2,
  executed_engine_actions = 1,
  executed_patches = 1,
  actions = { ... },
  progress = { ... },
}
```

`dry_run = true` 时只返回计划，不写文件也不调用回调。

### `plum.paths(options)`

返回解析后的四场地路径，不解析部署目标，也不探测前端：

```lua
{
  workspace = "/home/user/.rime",
  download_dir = "/home/user/.rime/pkg",
  source_dir = "/home/user/.rime/src",
  staging_dir = "/home/user/.rime/stage",
  target_dir = nil,                    -- 仅当显式设置或配置档指定
}
```

### `plum.workspace(options)`

返回解析后的场地路径、目标前端与本地已探测前端：

```lua
{
  workspace = "/home/user/.rime",
  download_dir = "/home/user/.rime/pkg",
  source_dir = "/home/user/.rime/src",
  staging_dir = "/home/user/.rime/stage",
  target_dir = "/home/user/.config/ibus/rime",
  frontend = "ibus-rime",             -- 可能为 nil
  frontends = {
    { type = "ibus-rime", user_dir = "/home/user/.config/ibus/rime" },
  },
}
```

### `plum.new_recipe(options)`

在 `options.cwd`（默认当前目录）创建配方模板。`options.name` 为空时在当前目录生成，否则创建同名子目录：

```lua
{
  path = "/tmp/demo/recipe.toml",
  template_type = "個人配置",
  schemas = { "luna_pinyin" },        -- 探测到的方案，可能为空
}
```

### `plum.target(options)`

按 `target_dir`、`frontend` 与工作区配置解析部署目标：

```lua
{ path = "/home/user/.config/ibus/rime", frontend = "ibus-rime" }
```

### `plum.deploy(options)`

把 `staging_dir` 部署到解析出的目标目录，并保护 `user.yaml`、`installation.yaml`、`sync/`、`*.userdb` 等用户数据：

```lua
{ staging = "...", target = "...", frontend = "ibus-rime" }
```

### 其他字段

| 字段 | 说明 |
| --- | --- |
| `plum.version` | 绑定版本 |
| `plum.capabilities` | `recipe_management`、`download`、`install`、`deploy`、`catalog_snapshot`、`interactive_selection`、`filesystem`、`parameter_tokens` 为 `true`；`embedded_engine` 为 `false`；`get` 仅在 Windows/macOS 为 `true` |

### `plum.get(options)`

调用共享 Rust 引擎更新器，下载 librime 发布附件并尝试更新引擎库。`rime-cli.lua get [version]` 直接调用此 API。

| 字段 | 说明 |
| --- | --- |
| `version` | 省略或空字符串时请求 GitHub 最新发布；非空值作为发布标签原样传递 |
| `host` | 替换附件下载 URL 中的 `github.com` 域名，不改变 GitHub API 地址 |
| `proxy` | HTTP 请求代理 |
| `token` | GitHub API 令牌；共享更新器还支持回退到 `GITHUB_TOKEN`、`GH_TOKEN` |

附件保存在进程当前目录，使用发布元数据中的 SHA-256 校验；已有文件校验匹配时复用。平台行为如下：

- Windows：选择 MSVC 附件，按共享更新器的架构检测选择位数；从注册表读取 `WeaselRoot`，解压后停止 `WeaselServer.exe`、替换 `rime.dll`、重启服务并清理解压目录。需要已安装的小狼毫及相应写入权限。
- macOS：选择 universal 附件，下载并校验后抛出“暂不支持自动解压更新引擎库”的错误；压缩包保留在当前目录，需要手动安装。
- Linux 等其他平台：联网前直接抛出 `engine updates are supported only on Windows and macOS`，`plum.capabilities.get` 为 `false`。

调用同步等待更新器结束；更新器返回成功时返回 `true`，错误转换为 Lua 错误，工作线程 panic 转换为 `engine updater panicked`。共享更新器中的 Windows 复制失败目前只打印错误，因此 `true` 不保证 `rime.dll` 已成功替换。`capabilities.get` 表示平台允许调用更新器，不保证自动安装成功。

此 API 只读取 `version`、`host`、`proxy`、`token`，不使用工作区、名录快照、`dry_run`、`no_download` 或 `progress` 选项，也不返回下述进度事件数组。

## 进度事件

`progress` 是操作完成后回放的事件数组。事件字段：

```lua
{
  phase = "start" | "transfer" | "resolve" | "checkout" | "done",
  label = "rime/rime-prelude",
  current = 0,
  total = 0,
  received_bytes = 0,
  message = "",
}
```

上游进度回调要求可跨线程，而 Lua 状态只能在调用线程访问，因此绑定先缓存事件，再在函数返回前转成 Lua 表。它不是实时 Lua 回调。

若需要在操作期间实时显示，传入 `progress = true`；绑定会同时把进度直接写到 stderr（终端下使用回车刷新，非终端下输出开始/完成行）。`rime-cli.lua` 默认开启，`-q` 关闭。

## 错误处理

所有原生错误都以 Lua 错误抛出，使用 `pcall` / `xpcall` 捕获：

```lua
local ok, result = pcall(plum.install, {
  workspace = "/tmp/rime-ws",
  recipes = { "rime/rime-luna-pinyin" },
})
if not ok then
  io.stderr:write(tostring(result), "\n")
end
```

## 当前边界

- 不直接执行 `add` / `patch` / `select`；`install` 通过 `pending` 返回，`apply` 通过 `on_engine_action` 回调交给 `rimeapi`。
- 不执行 `recipe.build` 脚本（上游同样拒绝非空构建脚本）。
- `get` 复用共享 Rust 更新器：Windows 支持更新小狼毫的引擎库，macOS 仅下载并校验后提示手动安装，其他平台直接报错；不更新整个前端程序。
- 依赖上游 `rime-plum` 的行为与修复，本绑定不重写依赖解析或安装规则。

## 测试

```sh
LUA_CPATH='./?.so' lua5.4 tests/rimeplum_test.lua
LUA_CPATH='./?.so' luajit tests/rimeplum_test.lua
```

测试覆盖配方解析、内置名录、依赖展开、文件分流安装、引擎动作延迟、部署用户数据保护。

命令行冒烟测试：

```sh
./lua tests/rime_cli_test.lua
RIMECLI_LUA="$PWD/luajit" ./lua tests/rime_cli_test.lua
```

完整命令行见 [`rime-cli.lua`](../rime-cli.lua)，基础骨架见
[`examples/rimeplum_cli.lua`](../examples/rimeplum_cli.lua)。
