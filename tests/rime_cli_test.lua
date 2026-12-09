#!/usr/bin/env lua
-- rime-cli.lua 的命令行冒煙測試 (不需要網絡).
--
-- 用法: ./lua tests/rime_cli_test.lua
-- 或:   RIMECLI_LUA=/usr/bin/luajit ./lua tests/rime_cli_test.lua

local sep = package.config:sub(1, 1)
local function script_dir()
  local source = debug.getinfo(1, 'S').source
  if source:sub(1, 1) == '@' then source = source:sub(2) end
  return source:match('^(.*)[/\\][^/\\]*$') or '.'
end

local function current_dir()
  local pwd = os.getenv('PWD') or os.getenv('CD')
  if pwd and pwd ~= '' then return pwd end
  local handle = io.popen(sep == '\\' and 'cd' or 'pwd -P')
  if handle then
    local value = handle:read('*l')
    handle:close()
    if value and value ~= '' then return value end
  end
  return '.'
end

local tests_dir = script_dir()
if tests_dir:sub(1, 1) ~= '/' and not tests_dir:match('^%a:[/\\]') then
  tests_dir = current_dir() .. sep .. tests_dir
end
local project_dir = tests_dir:match('^(.*)[/\\][^/\\]*$') or '.'
local cli = project_dir .. sep .. 'rime-cli.lua'
local interpreter = os.getenv('RIMECLI_LUA')
if interpreter == nil or interpreter == '' then
  interpreter = project_dir .. sep .. 'lua'
end

local function shell_quote(text)
  if sep == '\\' then return '"' .. text .. '"' end
  return "'" .. text:gsub("'", "'\\''") .. "'"
end

local exit_marker = '@@RIMECLI_EXIT@@'

-- 捕獲子進程輸出與退出碼。不能依賴 `io.popen():close()`:
-- LuaJIT 在子進程失敗時仍返回 true, 與 Lua 5.4 的 (nil, "exit", code) 不一致。
local function run(arguments)
  local tmp = os.tmpname()
  local target = sep == '\\' and ('"' .. tmp:gsub('/', '\\') .. '"') or shell_quote(tmp)
  local command
  if sep == '\\' then
    command = 'cmd /c "' .. interpreter .. ' ' .. cli .. ' ' .. arguments
      .. ' > ' .. target .. ' 2>&1 & echo ' .. exit_marker .. '%ERRORLEVEL%"'
  else
    command = shell_quote(interpreter) .. ' ' .. shell_quote(cli) .. ' ' .. arguments
      .. ' > ' .. target .. ' 2>&1; printf "\\n' .. exit_marker .. '%s\\n" "$?" >> ' .. target
  end
  os.execute(command)
  local handle = io.open(tmp, 'rb')
  local raw = handle and handle:read('*a') or ''
  if handle then handle:close() end
  os.remove(tmp)
  local code = tonumber(raw:match(exit_marker .. '(%d+)')) or 1
  local output = raw:gsub('\n?' .. exit_marker .. '%d+%s*$', '')
  return code == 0, output
end

local function assert_contains(text, needle, label)
  if not text:find(needle, 1, true) then
    error(string.format('%s: 輸出中未找到 [%s]\n%s', label, needle, text))
  end
end

local function assert_not_contains(text, needle, label)
  if text:find(needle, 1, true) then
    error(string.format('%s: 輸出中不應出現 [%s]\n%s', label, needle, text))
  end
end

local function file_exists(path)
  local handle = io.open(path, 'rb')
  if handle then handle:close(); return true end
  return false
end

local function make_temp_dir(name)
  local base = os.getenv('TMPDIR') or os.getenv('TEMP') or (sep == '\\' and '.' or '/tmp')
  local path = base .. sep .. string.format('%s-%d-%d', name, os.time(), math.random(100000, 999999))
  local mkdir = sep == '\\'
    and ('mkdir "' .. path:gsub('/', '\\') .. '" >NUL 2>NUL')
    or ('mkdir -p ' .. shell_quote(path))
  os.execute(mkdir)
  return path
end

local function remove_tree(path)
  os.execute(sep == '\\'
    and ('rmdir /s /q "' .. path:gsub('/', '\\') .. '" >NUL 2>NUL')
    or ('rm -rf ' .. shell_quote(path)))
end

local workspace = make_temp_dir('rime-cli-test')
local passed = 0
local function check(label, fn)
  fn()
  passed = passed + 1
  print('ok - ' .. label)
end

local ok, failure = pcall(function()
  check('env 輸出場地變量', function()
    local _, output = run(shell_quote('--workspace') .. ' ' .. shell_quote(workspace) .. ' env')
    assert_contains(output, 'RIME_WORKSPACE=' .. workspace, 'env')
    assert_contains(output, 'SOURCE_DIR=' .. workspace .. sep .. 'src', 'env')
    assert_contains(output, 'DETECTED_FRONTENDS=', 'env')
  end)

  check('env 查詢單個變量', function()
    local _, output = run(shell_quote('--workspace') .. ' ' .. shell_quote(workspace)
      .. ' env SOURCE_DIR')
    if output:gsub('%s+$', '') ~= workspace .. sep .. 'src' then
      error('env SOURCE_DIR 輸出不符: ' .. output)
    end
  end)

  check('list 列出內置名錄', function()
    local _, output = run(shell_quote('--workspace') .. ' ' .. shell_quote(workspace) .. ' list')
    assert_contains(output, ':octagram', 'list')
    assert_contains(output, 'luna-pinyin', 'list')
    assert_contains(output, '[配方集]', 'list')
  end)

  check('list --long 顯示參數詳情', function()
    local _, output = run(shell_quote('--workspace') .. ' ' .. shell_quote(workspace)
      .. ' list -l :octagram')
    assert_contains(output, '參數:', 'list -l')
    assert_contains(output, 'schema (必填)', 'list -l')
    assert_contains(output, 'variant (默認: hant; 可選: hant, hans)', 'list -l')
  end)

  check('new 生成配方模板', function()
    local recipe_dir = workspace .. sep .. 'new-recipe'
    local mkdir = sep == '\\'
      and ('mkdir "' .. recipe_dir:gsub('/', '\\') .. '" >NUL 2>NUL')
      or ('mkdir -p ' .. shell_quote(recipe_dir))
    os.execute(mkdir)
    local previous = os.getenv('PWD')
    -- rime-cli.lua 以進程當前目錄為配方位置; 由子 shell 切換目錄.
    local command = shell_quote(interpreter) .. ' ' .. shell_quote(cli)
      .. ' --workspace ' .. shell_quote(workspace) .. ' new demo 2>&1'
    local handle = io.popen(sep == '\\'
      and ('cd /d "' .. recipe_dir:gsub('/', '\\') .. '" && ' .. command)
      or ('cd ' .. shell_quote(recipe_dir) .. ' && ' .. command))
    local output = handle:read('*a')
    handle:close()
    assert_contains(output, '已創建', 'new')
    if not file_exists(recipe_dir .. sep .. 'demo' .. sep .. 'recipe.toml') then
      error('new 未生成 demo/recipe.toml\n' .. output)
    end
  end)

  check('new 模板可用 install --dry-run 預覽', function()
    local recipe_dir = workspace .. sep .. 'new-recipe' .. sep .. 'demo'
    local command = shell_quote(interpreter) .. ' ' .. shell_quote(cli)
      .. ' --workspace ' .. shell_quote(workspace) .. ' install --dry-run --no-download 2>&1'
    local handle = io.popen(sep == '\\'
      and ('cd /d "' .. recipe_dir:gsub('/', '\\') .. '" && ' .. command)
      or ('cd ' .. shell_quote(recipe_dir) .. ' && ' .. command))
    local output = handle:read('*a')
    handle:close()
    assert_contains(output, 'install', 'install --dry-run')
    assert_contains(output, 'patch default:/menu/page_size = 9', 'install --dry-run')
  end)

  check('未知命令報錯', function()
    local ok_run, output = run('no-such-command')
    if ok_run then error('未知命令應返回非零狀態') end
    assert_contains(output, '未知命令', 'unknown command')
  end)

  -- 引擎命令僅在 rimeapi 可用時測試.
  local engine_available = pcall(require, 'rimeapi')
  if engine_available then
    check('build 缺少基礎配置時提供修復提示', function()
      local ok_run, output = run('--workspace ' .. shell_quote(workspace .. sep .. 'empty-build')
        .. ' build')
      if ok_run then error('空工作區構建應失敗') end
      assert_contains(output, 'default.yaml', 'build')
      assert_contains(output, 'install prelude', 'build')
      assert_contains(output, 'install luna-pinyin', 'build')
    end)
    check('add/patch/select 寫入引擎配置', function()
      local _, add_output = run(shell_quote('--workspace') .. ' ' .. shell_quote(workspace)
        .. ' add luna_pinyin')
      assert_not_contains(add_output, '錯誤:', 'add')
      if not file_exists(workspace .. sep .. 'src' .. sep .. 'default.custom.yaml') then
        error('add 未生成 default.custom.yaml\n' .. add_output)
      end

      local _, patch_output = run(shell_quote('--workspace') .. ' ' .. shell_quote(workspace)
        .. ' patch default menu/page_size 9')
      assert_contains(patch_output, '補丁打好了', 'patch')

      local _, select_output = run(shell_quote('--workspace') .. ' ' .. shell_quote(workspace)
        .. ' select luna_pinyin')
      assert_contains(select_output, '已選擇輸入方案: luna_pinyin', 'select')
      if not file_exists(workspace .. sep .. 'target' .. sep .. 'user.yaml') then
        error('select 未生成 target/user.yaml\n' .. select_output)
      end
    end)
  else
    print('skip - rimeapi 不可用, 跳過引擎命令測試')
  end
end)

remove_tree(workspace)

if not ok then
  io.stderr:write('測試失敗: ' .. tostring(failure) .. '\n')
  os.exit(1)
end

print(string.format('全部通過 (%d 項)', passed))
