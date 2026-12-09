-- Minimal rime-cli-style front end built on the rimeplum binding.
--
-- Examples:
--   LUA_CPATH='./?.so' lua5.4 examples/rimeplum_cli.lua catalog preset
--   LUA_CPATH='./?.so' lua5.4 examples/rimeplum_cli.lua resolve :preset
--   LUA_CPATH='./?.so' lua5.4 examples/rimeplum_cli.lua install --no-download .
--   LUA_CPATH='./?.so' lua5.4 examples/rimeplum_cli.lua deploy --target ~/.config/ibus/rime
--
-- Engine actions (add/patch/select) are printed as pending for the caller to
-- apply through rimeapi; this script only manages recipes and files.

local plum = require('rimeplum')

local function usage()
  io.stderr:write([[
用法: rimeplum_cli.lua <command> [options] [args]

命令:
  catalog [filter...]       列出配方名录
  resolve <recipe...>       展开配方计划
  download <recipe...>      同步仓库并展开计划
  install <recipe...>       安装文件动作
  target                    解析部署目标
  deploy                    部署 staging 到目标

选项:
  --workspace DIR           工作区根目录 (默认 ~/.rime)
  --profile NAME            使用 config.toml 中的配置档
  --local-dir DIR           本地配方目录
  --target DIR              覆盖部署目标
  --frontend NAME           按前端解析部署目标
  --no-download             禁止联网
  --dry-run                 只展开计划
  --defer-engine-actions    仅安装文件并返回 pending 引擎动作
  --host HOST --proxy URL --token TOKEN
]])
  os.exit(1)
end

local options = {}
local positional = {}
local index = 1
while index <= #arg do
  local value = arg[index]
  local function take()
    index = index + 1
    if index > #arg then
      error(value .. ' 需要一个参数')
    end
    return arg[index]
  end

  if value == '--workspace' then
    options.workspace = take()
  elseif value == '--profile' then
    options.profile = take()
  elseif value == '--local-dir' then
    options.local_dir = take()
  elseif value == '--target' then
    options.target_dir = take()
  elseif value == '--frontend' then
    options.frontend = take()
  elseif value == '--host' then
    options.host = take()
  elseif value == '--proxy' then
    options.proxy = take()
  elseif value == '--token' then
    options.token = take()
  elseif value == '--no-download' then
    options.no_download = true
  elseif value == '--dry-run' then
    options.dry_run = true
  elseif value == '--defer-engine-actions' then
    options.defer_engine_actions = true
  elseif value == '--help' or value == '-h' then
    usage()
  elseif value:sub(1, 2) == '--' then
    error('未知选项: ' .. value)
  else
    positional[#positional + 1] = value
  end
  index = index + 1
end

local command = table.remove(positional, 1)
if not command then
  usage()
end

local function print_actions(actions)
  for _, action in ipairs(actions) do
    if action.kind == 'install' then
      io.write('install ', action.source, '\n')
    elseif action.kind == 'add' then
      io.write('add ', table.concat(action.schemas, ' '), '\n')
    elseif action.kind == 'patch' then
      io.write('patch ', action.config, ' ', action.key, ' ', action.value, '\n')
    elseif action.kind == 'select' then
      io.write('select ', action.schema, '\n')
    end
  end
end

if command == 'catalog' then
  options.filter = positional
  local result = plum.catalog(options)
  for _, entry in ipairs(result.entries) do
    io.write(entry.category, '\t', entry.reference, '\t', entry.name, '\n')
  end
elseif command == 'resolve' or command == 'download' or command == 'install' then
  if #positional == 0 then
    error(command .. ' 至少需要一个配方引用')
  end
  options.recipes = positional

  if command == 'resolve' then
    local result = plum.resolve(options)
    print_actions(result.actions)
  elseif command == 'download' then
    local result = plum.download(options)
    print_actions(result.actions)
  else
    local result = plum.install(options)
    io.stderr:write(('已更新 %d 个文件\n'):format(result.updated_files))
    if #result.pending > 0 then
      io.stderr:write('以下引擎动作需交给 rimeapi 执行:\n')
      print_actions(result.pending)
    end
  end
elseif command == 'target' then
  local result = plum.target(options)
  io.write(result.path, '\n')
elseif command == 'deploy' then
  local result = plum.deploy(options)
  io.write('已部署到 ', result.target, '\n')
else
  error('未知命令: ' .. command)
end
