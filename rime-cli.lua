#!/usr/bin/env lua
-- rime-cli.lua: 以 Lua 實現的 Rime 配方管理器命令行.
--
-- 配方/名錄/下載/安裝/部署等倉庫操作由 rimeplum (Rust rime-plum 的 Lua 綁定) 完成;
-- 需要 librime 的引擎操作 (add/build/patch/select/test) 經 rimeapi 調用.
-- 使用前請先執行 scripts/build-rimeplum.sh 並具備已構建的 rimeapi.

local function script_dir()
  local source = debug.getinfo(1, 'S').source
  if source:sub(1, 1) == '@' then source = source:sub(2) end
  return source:match('^(.*)[/\\][^/\\]*$') or '.'
end

local sep = package.config:sub(1, 1)
local dir = script_dir()
-- 平台优先: Windows 先找 dll, macOS 先找 dylib, 其余先找 so
local native_exts
if sep == '\\' then
  native_exts = { 'dll', 'so', 'dylib' }
elseif (type(jit) == 'table' and jit.os == 'OSX') or (os.getenv('OSTYPE') or ''):match('^darwin') then
  native_exts = { 'dylib', 'so', 'dll' }
else
  native_exts = { 'so', 'dylib', 'dll' }
end
do
  local patterns = {}
  for _, ext in ipairs(native_exts) do
    patterns[#patterns + 1] = dir .. sep .. '?.' .. ext
  end
  package.cpath = package.cpath .. ';' .. table.concat(patterns, ';')
  package.path = package.path .. ';' .. dir .. sep .. '?.lua'
end

local plum = require('rimeplum')

-- Windows 控制台默認使用本地代碼頁 (如 GBK), 直接輸出 UTF-8 會顯示為亂碼.
-- 借用 rimeapi 的 set_console_codepage 切換到 UTF-8, 退出時再恢復.
local console_codepage
if package.config:sub(1, 1) == '\\' then
  local ok = pcall(require, 'rimeapi')
  if ok and type(set_console_codepage) == 'function' then
    console_codepage = set_console_codepage(65001)
  end
end

-- ---------------------------------------------------------------------------
-- 基礎工具
-- ---------------------------------------------------------------------------

local flags = {
  workspace = nil,
  profile = nil,
  download_dir = nil,
  source_dir = nil,
  staging_dir = nil,
  target_dir = nil,
  frontend = nil,
  host = nil,
  proxy = nil,
  token = nil,
  quiet = false,
  verbose = 0,
  no_download = false,
  dry_run = false,
  select = false,
  build = false,
  deploy = false,
  long = false,
  help = false,
}

local function env_value(name)
  local value = os.getenv(name)
  if value == nil or value == '' then return nil end
  return value
end

flags.workspace = env_value('RIME_WORKSPACE')
flags.profile = env_value('RIME_PROFILE')
flags.download_dir = env_value('DOWNLOAD_DIR')
flags.source_dir = env_value('SOURCE_DIR')
flags.staging_dir = env_value('STAGING_DIR')
flags.target_dir = env_value('TARGET_DIR')
flags.frontend = env_value('RIME_FRONTEND')

local function fail(message)
  error(message, 0)
end

local function info(fmt, ...)
  if not flags.quiet then
    io.stderr:write(string.format(fmt, ...) .. '\n')
  end
end

local function trim(text)
  return (text:gsub('^%s+', ''):gsub('%s+$', ''))
end

local function join(a, b)
  if b == nil or b == '' then return a end
  local first = b:sub(1, 1)
  if first == '/' or first == '\\' or b:match('^%a:[/\\]') then return b end
  local last = a:sub(-1)
  if last == '/' or last == '\\' then return a .. b end
  return a .. sep .. b
end

local function mkdir_p(path)
  if path == nil or path == '' then return end
  assert(plum.mkdir(path), 'Cannot create directory: ' .. path)
end

local function remove_tree(path)
  if path == nil or path == '' then return end
  plum.remove(path, true)
end

local function file_exists(path)
  local handle = io.open(path, 'rb')
  if handle then
    handle:close()
    return true
  end
  return false
end

-- 粗略終端寬度: 非 ASCII 字符按 2 列計, 足以對齊 CJK 名稱.
local function text_width(text)
  local width = 0
  local index = 1
  local length = #text
  while index <= length do
    local byte = text:byte(index)
    if byte == nil then break end
    if byte < 0x80 then
      width = width + 1
    elseif byte < 0xE0 then
      width = width + 1
      index = index + 1
    elseif byte < 0xF0 then
      width = width + 2
      index = index + 2
    else
      width = width + 2
      index = index + 3
    end
    index = index + 1
  end
  return width
end

local function right_pad(text, width)
  local actual = text_width(text)
  if actual >= width then return text end
  return text .. string.rep(' ', width - actual)
end

local function clamp(value, low, high)
  if value < low then return low end
  if value > high then return high end
  return value
end

local function clone_options()
  local options = {}
  for _, key in ipairs({
    'workspace', 'profile', 'download_dir', 'source_dir', 'staging_dir',
    'target_dir', 'frontend', 'host', 'proxy', 'token',
  }) do
    local value = flags[key]
    if value ~= nil and (value ~= '' or key == 'profile') then options[key] = value end
  end
  options.local_dir = plum.current_dir()
  options.no_download = flags.no_download
  options.dry_run = flags.dry_run
  options.progress = not flags.quiet
  return options
end

-- ---------------------------------------------------------------------------
-- 名錄顯示與交互選擇
-- ---------------------------------------------------------------------------

local function param_summary(entry)
  local parts = {}
  local defs = entry.param_defs or {}
  for _, key in ipairs(entry.param_order or {}) do
    local def = defs[key] or {}
    local piece = key
    if def.required then
      piece = piece .. '*'
    elseif def.default ~= nil then
      piece = piece .. '=' .. def.default
    end
    if def.values and #def.values > 0 then
      piece = piece .. ' [' .. table.concat(def.values, '|') .. ']'
    end
    if def.description ~= nil then
      piece = piece .. ' (' .. def.description .. ')'
    end
    parts[#parts + 1] = piece
  end
  return table.concat(parts, ', ')
end

local function format_dependency(dependency)
  if type(dependency) == 'string' then return dependency end
  if type(dependency) == 'table' then
    local recipe = dependency.recipe or ''
    local params = dependency.params or {}
    local keys = {}
    for key in pairs(params) do keys[#keys + 1] = key end
    table.sort(keys)
    if #keys == 0 then return recipe end
    local parts = {}
    for _, key in ipairs(keys) do
      parts[#parts + 1] = key .. '=' .. params[key]
    end
    return recipe .. ' ' .. table.concat(parts, ' ')
  end
  return tostring(dependency)
end

local function format_list(entries, detail, grouped)
  if #entries == 0 then
    return '當前名錄中未找到匹配的配方\n'
  end

  local reference_width = 10
  local name_width = 10
  for _, entry in ipairs(entries) do
    reference_width = math.max(reference_width, text_width(entry.reference or ''))
    name_width = math.max(name_width, text_width(entry.name or ''))
  end
  reference_width = clamp(reference_width, 10, 24)
  name_width = clamp(name_width, 10, 22)

  local output = {}
  local previous_category = nil
  for _, entry in ipairs(entries) do
    if grouped and previous_category ~= entry.category_name then
      if previous_category ~= nil then output[#output + 1] = '' end
      output[#output + 1] = '[' .. (entry.category_name or entry.category or '') .. ']'
      previous_category = entry.category_name
    end

    local reference = entry.reference or ''
    local name = entry.name or ''
    if detail then
      if name == '' then
        output[#output + 1] = '  ' .. reference
      else
        output[#output + 1] = '  ' .. right_pad(reference, reference_width) .. '  ' .. name
      end
      if entry.description ~= nil and entry.description ~= '' then
        output[#output + 1] = '    說明: ' .. entry.description
      end
      if entry.source ~= nil and entry.source ~= '' then
        output[#output + 1] = '    倉庫: ' .. entry.source
      end
      local dependencies = entry.dependencies or {}
      if #dependencies > 0 then
        local formatted = {}
        for _, dependency in ipairs(dependencies) do
          formatted[#formatted + 1] = format_dependency(dependency)
        end
        output[#output + 1] = '    依賴: ' .. table.concat(formatted, ', ')
      end
      if #(entry.param_order or {}) > 0 then
        output[#output + 1] = '    參數:'
        local defs = entry.param_defs or {}
        for _, key in ipairs(entry.param_order) do
          local def = defs[key] or {}
          local attributes = {}
          if def.required then attributes[#attributes + 1] = '必填' end
          if def.default ~= nil then attributes[#attributes + 1] = '默認: ' .. def.default end
          if def.values and #def.values > 0 then
            attributes[#attributes + 1] = '可選: ' .. table.concat(def.values, ', ')
          end
          local attributes_text = #attributes > 0 and (' (' .. table.concat(attributes, '; ') .. ')') or ''
          local description_text = def.description ~= nil and (': ' .. def.description) or ''
          output[#output + 1] = '      - ' .. key .. attributes_text .. description_text
        end
      end
    else
      local summary = entry.summary or ''
      if summary == '' then
        output[#output + 1] = '  ' .. right_pad(reference, reference_width) .. '  ' .. name
      else
        output[#output + 1] = '  ' .. right_pad(reference, reference_width) .. '  '
          .. right_pad(name, name_width) .. '  ' .. summary
      end
      if #(entry.param_order or {}) > 0 then
        output[#output + 1] = string.rep(' ', reference_width + 4) .. '參數: ' .. param_summary(entry)
      end
    end
  end
  return table.concat(output, '\n') .. '\n'
end

local function interactive_select(verb, keywords, allow_download)
  local options = clone_options()
  options.filter = keywords
  options.no_download = not allow_download
  options.action = verb
  local result = plum.select_recipes(options)
  return result.recipes, result.catalog
end

-- ---------------------------------------------------------------------------
-- 安裝參數解析
-- ---------------------------------------------------------------------------

local function parse_recipe_tokens(tokens)
  return plum.parse_install_args(tokens, plum.current_dir())
end

-- ---------------------------------------------------------------------------
-- 引擎 (rimeapi) 操作
-- ---------------------------------------------------------------------------

local RimeApi
local RimeTraits
local RimeConfig
local RimeSchemaList
local RimeLeversApi
local engine_ready = false
local engine_traits

local function ensure_engine()
  if engine_ready then return end
  local ok, err = pcall(require, 'rimeapi')
  if not ok then
    fail('此命令需要 rimeapi 引擎模塊, 加載失敗: ' .. tostring(err))
  end
  RimeApi = RimeApi or _G.RimeApi
  RimeTraits = RimeTraits or _G.RimeTraits
  RimeConfig = RimeConfig or _G.RimeConfig
  RimeSchemaList = RimeSchemaList or _G.RimeSchemaList
  RimeLeversApi = RimeLeversApi or _G.RimeLeversApi
  if type(RimeApi) ~= 'function' or type(RimeTraits) ~= 'function' then
    fail('rimeapi 未導出 RimeApi/RimeTraits')
  end
  engine_ready = true
end

local workspace_paths_cache
local function workspace_paths()
  if workspace_paths_cache == nil then
    workspace_paths_cache = plum.paths(clone_options())
  end
  return workspace_paths_cache
end

local function new_traits(shared, user, prebuilt, staging)
  ensure_engine()
  local traits = RimeTraits()
  traits.app_name = 'rime-cli'
  traits.log_dir = ''
  traits.min_log_level = flags.quiet and 2 or (flags.verbose > 0 and 0 or 1)
  traits.shared_data_dir = shared
  traits.user_data_dir = user
  traits.prebuilt_data_dir = prebuilt
  traits.staging_dir = staging
  traits.distribution_name = 'rime-cli'
  traits.distribution_code_name = 'rime-cli'
  traits.distribution_version = '0.1.0'
  return traits
end

-- Run every cleanup even if the operation or an earlier cleanup throws.
local function engine_scope(body)
  local cleanups = {}
  local ok, err = pcall(body, function(fn) cleanups[#cleanups + 1] = fn end)
  for index = #cleanups, 1, -1 do
    local closed, close_err = pcall(cleanups[index])
    if not closed then
      err = (ok and '' or tostring(err) .. '\n') .. tostring(close_err)
      ok = false
    end
  end
  if not ok then fail(err) end
end

-- Opening a user config succeeds even when its YAML failed to load.
local function validate_config(api, path, optional)
  local handle, err, code = io.open(path, 'rb')
  if not handle then
    if optional and code == 2 then return false end
    fail('Cannot read config: ' .. path .. ': ' .. tostring(err))
  end
  local text, read_err = handle:read('*a')
  handle:close()
  if not text then fail(read_err) end
  engine_scope(function(defer)
    local config = RimeConfig()
    defer(function() api:config_close(config) end)
    assert(api:config_load_string(config, text), 'Invalid YAML: ' .. path)
    local iter = _G.RimeConfigIterator()
    assert(api:config_begin_map(iter, config, ''), 'Expected config map: ' .. path)
    api:config_end(iter)
  end)
  return true
end

local function engine_setup(paths)
  ensure_engine()
  local build = join(paths.staging_dir, 'build')
  mkdir_p(paths.source_dir)
  mkdir_p(build)
  engine_traits = new_traits(paths.source_dir, paths.source_dir, build, build)
  RimeApi():setup(engine_traits)
end

local function engine_build()
  ensure_engine()
  local api = RimeApi()
  engine_scope(function(defer)
    defer(function() api:finalize() end)
    api:deployer_initialize(engine_traits)
    if not api:deploy() then
      local default_yaml = join(workspace_paths().source_dir, 'default.yaml')
      if not file_exists(default_yaml) then
        fail('製備輸入法固件失敗: 缺少基礎配置 ' .. default_yaml
          .. '\n請先 install prelude, 再用 add <方案 ID> 設定方案列表後 build。'
          .. '\n安裝朙月拼音可用 install luna-pinyin, 名錄配方會包含 prelude 和 essay;'
          .. ' 直接安裝 rime/rime-luna-pinyin 不會套用名錄依賴。')
      end
      fail('製備輸入法固件失敗')
    end
  end)
end

local function engine_add(schemas)
  ensure_engine()
  local api = RimeApi()
  engine_scope(function(defer)
    defer(function() api:finalize() end)
    api:deployer_initialize(engine_traits)

    validate_config(api, join(engine_traits.user_data_dir, 'default.custom.yaml'), true)
    local config = RimeConfig()
    defer(function() assert(api:config_close(config), 'Cannot close default.custom') end)
    assert(api:user_config_open('default.custom', config), 'Cannot open default.custom')
    local existing = {}
    local count = api:config_list_size(config, 'patch/schema_list')
    for index = 0, count - 1 do
      local schema = api:config_get_cstring(config, string.format('patch/schema_list/@%d/schema', index))
      if schema ~= nil then existing[schema] = true end
    end
    for _, schema in ipairs(schemas) do
      if not existing[schema] then
        assert(api:config_set_string(config, 'patch/schema_list/@next/schema', schema),
          'Cannot add schema: ' .. schema)
        existing[schema] = true
      end
    end
  end)
end

local function engine_patch(config_id, key, value)
  ensure_engine()
  local api = RimeApi()
  engine_scope(function(defer)
    local value_config = RimeConfig()
    defer(function() api:config_close(value_config) end)
    if not api:config_load_string(value_config, value) then
      fail('無效的 YAML 值: ' .. value)
    end

    local levers = RimeLeversApi()
    local custom_path = join(engine_traits.user_data_dir,
      config_id:gsub('%.schema$', '') .. '.custom.yaml')
    local existed = validate_config(api, custom_path, true)
    local settings = levers:custom_settings_init(config_id, 'rime-cli')
    if settings == nil then
      fail('無法初始化自定義配置: ' .. config_id)
    end
    defer(function() levers:custom_settings_destroy(settings) end)
    local loaded = levers:load_settings(settings)
    assert(loaded or not existed, 'Cannot load custom config: ' .. custom_path)
    assert(levers:customize_item(settings, key, value_config), 'Cannot customize: ' .. key)
    assert(levers:save_settings(settings), 'Cannot save: ' .. custom_path)
    info('補丁打好了. %s:/%s', config_id, key)
  end)
end

local function engine_select(target_dir, schema)
  ensure_engine()
  mkdir_p(target_dir)
  local traits = new_traits(target_dir, target_dir, target_dir, target_dir)
  local api = RimeApi()
  engine_scope(function(defer)
    defer(function() api:finalize() end)
    api:setup(traits)
    api:deployer_initialize(traits)

    validate_config(api, join(target_dir, 'user.yaml'), true)
    local config = RimeConfig()
    defer(function() assert(api:config_close(config), 'Cannot close user config') end)
    if not api:user_config_open('user', config) then
      fail('無法打開目標目錄的 user.yaml')
    end
    assert(api:config_set_string(config, 'var/previously_selected_schema', schema),
      'Cannot select schema: ' .. schema)
  end)
end

local function engine_test(staging_dir, schemas)
  ensure_engine()
  local build = join(staging_dir, 'build')
  local default_yaml = join(build, 'default.yaml')
  if not file_exists(default_yaml) then
    fail('整備區尚未完成構建, 缺少文件: ' .. default_yaml)
  end

  engine_scope(function(defer)
    local temp_root = plum.tempdir('rime-test-')
    defer(function() remove_tree(temp_root) end)
    local temp_build = join(temp_root, 'build')
    mkdir_p(temp_build)

    local traits = new_traits(staging_dir, temp_root, build, temp_build)
    local api = RimeApi()
    defer(function() api:finalize() end)
    validate_config(api, default_yaml)
    api:setup(traits)
    api:initialize(traits)

    local session = api:create_session()
    if session == nil or session.id == 0 then
      fail('無法創建 Rime 測試會話')
    end
    defer(function() assert(api:destroy_session(session), 'Cannot destroy test session') end)

    local targets = {}
    for _, schema in ipairs(schemas) do targets[#targets + 1] = schema end
    if #targets == 0 then
      local schema_list = RimeSchemaList()
      defer(function() api:free_schema_list(schema_list) end)
      assert(api:get_schema_list(schema_list), 'Cannot enumerate schemas')
      for _, item in ipairs(schema_list.list) do
        targets[#targets + 1] = item.schema_id
      end
    end
    assert(#targets > 0, 'No schemas to test')

    for _, schema in ipairs(targets) do
      assert(schema ~= '' and not schema:find('[/\\]') and schema ~= '..', 'Invalid schema ID')
      local schema_path = join(build, schema .. '.schema.yaml')
      validate_config(api, schema_path)
      engine_scope(function(close)
        local config = RimeConfig()
        close(function() api:config_close(config) end)
        assert(api:schema_open(schema, config), 'Cannot open schema: ' .. schema)
        assert(api:config_get_cstring(config, 'schema/schema_id') == schema,
          'Schema ID mismatch: ' .. schema_path)
        for index = 0, api:config_list_size(config, 'engine/translators') - 1 do
          local translator = api:config_get_cstring(config, 'engine/translators/@' .. index) or ''
          local kind, namespace = translator:match('^([^@]+)@(.+)$')
          kind = kind or translator
          namespace = namespace or 'translator'
          if kind == 'script_translator' or kind == 'table_translator' then
            local dictionary = api:config_get_cstring(config, namespace .. '/dictionary')
            if dictionary and dictionary ~= '' then
              local prism = api:config_get_cstring(config, namespace .. '/prism') or dictionary
              -- librime loads packs opportunistically; only the primary table and prism are required.
              local artifacts = { dictionary .. '.table.bin', prism .. '.prism.bin' }
              for _, artifact in ipairs(artifacts) do
                local handle = io.open(join(build, artifact), 'rb')
                assert(handle, 'Missing dictionary artifact: ' .. artifact)
                local size = handle:seek('end')
                handle:close()
                assert(size and size > 0, 'Empty dictionary artifact: ' .. artifact)
              end
            end
          end
        end
      end)
      assert(api:select_schema(session, schema), '無法選中輸入方案: ' .. schema)
      assert(api:simulate_key_sequence(session, 'rime'), '輸入方案按鍵模擬失敗: ' .. schema)
      api:clear_composition(session)
      info('方案測試通過: %s', schema)
    end
  end)
end

-- ---------------------------------------------------------------------------
-- 命令
-- ---------------------------------------------------------------------------

local function target_info()
  return plum.target(clone_options())
end

local function cmd_env(positional)
  local paths = plum.workspace(clone_options())
  local frontend_name = paths.frontend or ''
  local detected = {}
  for _, frontend in ipairs(paths.frontends or {}) do
    detected[#detected + 1] = string.format('%s (%s)', frontend.type, frontend.user_dir)
  end
  local detected_text = table.concat(detected, ', ')

  local entries = {
    { 'RIME_WORKSPACE', paths.workspace },
    { 'DOWNLOAD_DIR', paths.download_dir },
    { 'SOURCE_DIR', paths.source_dir },
    { 'STAGING_DIR', paths.staging_dir },
    { 'TARGET_DIR', paths.target_dir },
    { 'RIME_FRONTEND', frontend_name },
    { 'DETECTED_FRONTENDS', detected_text },
  }

  if #positional == 0 then
    for _, entry in ipairs(entries) do
      io.write(entry[1] .. '=' .. tostring(entry[2]) .. '\n')
    end
    return
  end

  for _, requested in ipairs(positional) do
    local found = nil
    for _, entry in ipairs(entries) do
      if entry[1]:lower() == requested:lower() then
        found = entry[2]
        break
      end
    end
    if found == nil then
      fail(string.format('未知的環境變量名: %s (可選: RIME_WORKSPACE, DOWNLOAD_DIR, SOURCE_DIR, STAGING_DIR, TARGET_DIR, RIME_FRONTEND, DETECTED_FRONTENDS)', requested))
    end
    io.write(tostring(found) .. '\n')
  end
end

local function cmd_list(positional)
  local options = clone_options()
  options.no_download = true
  options.dry_run = true
  options.filter = positional
  local result = plum.catalog(options)

  local grouped = true
  for _, keyword in ipairs(positional) do
    if trim(keyword) ~= '' then
      grouped = false
      break
    end
  end
  io.write(format_list(result.entries, flags.long, grouped))
end

local function cmd_new(positional)
  local options = clone_options()
  plum.workspace(options)
  local result = plum.new_recipe({ cwd = options.local_dir, name = positional[1] })
  if #(result.schemas or {}) == 0 then
    info('已創建%s配方模板: %s', result.template_type, result.path)
  else
    info('已創建%s配方模板 (探測到方案: %s): %s',
      result.template_type, table.concat(result.schemas, ', '), result.path)
  end
end

local function cmd_download(positional)
  local steps, catalog
  if flags.select then
    steps, catalog = interactive_select('下載', positional, true)
    if #steps == 0 then
      info('已取消選擇, 未下載任何配方')
      return
    end
  else
    steps = parse_recipe_tokens(positional)
  end

  local options = clone_options()
  options.recipes = steps
  options.catalog = catalog
  options.dry_run = false

  local result = plum.download(options)

  local recipe_count = 0
  for _, action in ipairs(result.actions or {}) do
    if action.kind == 'install' and action.source_kind == 'recipe' then
      recipe_count = recipe_count + 1
    end
  end
  if recipe_count > 0 then
    info('配方包下載完畢 (共 %d 份配方)', recipe_count)
  end
end

local function describe_action(action)
  if action.kind == 'install' then return 'install ' .. tostring(action.source) end
  if action.kind == 'add' then return 'add ' .. table.concat(action.schemas or {}, ', ') end
  if action.kind == 'patch' then
    return string.format('patch %s:/%s = %s', action.config, action.key, action.value)
  end
  if action.kind == 'select' then return 'select ' .. tostring(action.schema) end
  return tostring(action.kind)
end

local function engine_action_handler(action)
  if action.kind == 'add' then
    engine_setup(workspace_paths())
    engine_add(action.schemas or {})
  elseif action.kind == 'patch' then
    engine_setup(workspace_paths())
    engine_patch(action.config, action.key, action.value)
  elseif action.kind == 'select' then
    local target = target_info()
    engine_select(target.path, action.schema)
    info('已選擇輸入方案: %s (%s)', action.schema, join(target.path, 'user.yaml'))
  end
end

local function cmd_install(positional)
  local steps, catalog
  if flags.select then
    steps, catalog = interactive_select('安裝', positional, flags.no_download == false)
    if #steps == 0 then
      info('已取消選擇, 未安裝任何配方')
      return
    end
  else
    steps = parse_recipe_tokens(positional)
  end

  local options = clone_options()
  options.recipes = steps
  options.catalog = catalog

  if flags.dry_run then
    local result = plum.apply(options)
    for index, action in ipairs(result.actions or {}) do
      io.write(string.format('%2d. %s\n', index, describe_action(action)))
    end
    if flags.build or flags.deploy then
      io.write('    -> build\n')
    end
    if flags.deploy then
      local target = target_info()
      io.write('    -> test\n')
      io.write('    -> deploy ' .. target.path .. '\n')
    end
    return
  end

  options.on_engine_action = engine_action_handler
  local result = plum.apply(options)

  local installed = result.installed_recipes or 0
  local updated = result.updated_files or 0
  local patches = result.executed_patches or 0
  if updated == 0 then
    if patches > 0 then
      info('配方執行完畢 (檢視 %d 份配方, %d 項補丁, 未動任何文件)', installed, patches)
    else
      info('未動任何文件')
    end
  elseif patches > 0 then
    info('已安裝 %d 份配方, 執行 %d 項補丁, 共更新 %d 卷文件', installed, patches, updated)
  else
    info('已安裝 %d 份配方, 共更新 %d 卷文件', installed, updated)
  end

  if flags.build or flags.deploy then
    local paths = workspace_paths()
    engine_setup(paths)
    engine_build()
  end

  if flags.deploy then
    local paths = workspace_paths()
    engine_test(paths.staging_dir, {})
    local target = target_info()
    if target.frontend ~= nil then
      info('目標前端: %s (%s)', target.frontend, target.path)
    end
    plum.deploy(clone_options())
    info('已部署至目標位置: %s', target.path)
  end
end

local function cmd_add(positional)
  engine_setup(workspace_paths())
  engine_add(positional)
end

local function cmd_build()
  engine_setup(workspace_paths())
  engine_build()
end

local function cmd_deploy()
  local target = target_info()
  if target.frontend ~= nil then
    info('目標前端: %s (%s)', target.frontend, target.path)
  end
  plum.deploy(clone_options())
  info('已部署至目標位置: %s', target.path)
end

local function cmd_patch(positional)
  if #positional < 3 then
    fail('用法: rime-cli.lua patch <config> <key> <value>')
  end
  engine_setup(workspace_paths())
  engine_patch(positional[1], positional[2], positional[3])
end

local function cmd_select(positional)
  if #positional < 1 then
    fail('用法: rime-cli.lua select <schema>')
  end
  local target = target_info()
  if target.frontend ~= nil then
    info('目標前端: %s (%s)', target.frontend, target.path)
  end
  engine_select(target.path, positional[1])
  info('已選擇輸入方案: %s (%s)', positional[1], join(target.path, 'user.yaml'))
end

local function cmd_test(positional)
  engine_test(workspace_paths().staging_dir, positional)
end

local function cmd_get(positional)
  local options = clone_options()
  options.version = positional[1]
  plum.get(options)
end

local commands = {
  add = cmd_add,
  build = cmd_build,
  deploy = cmd_deploy,
  download = cmd_download,
  env = cmd_env,
  get = cmd_get,
  install = cmd_install,
  list = cmd_list,
  new = cmd_new,
  patch = cmd_patch,
  select = cmd_select,
  test = cmd_test,
}

-- ---------------------------------------------------------------------------
-- 參數解析與入口
-- ---------------------------------------------------------------------------

local command_args = {
  add = '[SCHEMATA]...', build = '', deploy = '',
  download = '[RECIPES]...', env = '[VARS]...', get = '[TAG]',
  install = '[RECIPES]...', list = '[KEYWORDS]...', new = '[NAME]',
  patch = '<CONFIG> <KEY> <VALUE>', select = '<SCHEMA>', test = '[SCHEMATA]...',
}

local option_scope = {
  host = { download = true, install = true, get = true },
  proxy = { download = true, install = true, get = true },
  token = { download = true, install = true, get = true },
  select = { download = true, install = true },
  ['no-download'] = { install = true }, ['dry-run'] = { install = true },
  build = { install = true }, deploy = { install = true }, long = { list = true },
}

local function usage(command)
  if command then
    io.write('Usage: rime-cli.lua ' .. command .. ' [OPTIONS] ' .. command_args[command] .. '\n\n')
    io.write('Global options: --workspace DIR, --profile NAME, --download-dir DIR,\n'
      .. '  --source-dir DIR, --staging-dir DIR, --target-dir DIR, --frontend NAME,\n'
      .. '  -q/--quiet, -v/--verbose (repeatable), --help, -V/--version\n')
    if option_scope.host[command] then
      io.write('  -h, --host HOST\n  -p, --proxy URL\n  -t, --token TOKEN\n')
    else
      io.write('  -h, --help\n')
    end
    if option_scope.select[command] then io.write('  -s, --select\n') end
    if command == 'install' then
      io.write('  --no-download\n  --dry-run\n  --build\n  --deploy\n')
    elseif command == 'list' then
      io.write('  -l, --long\n')
    end
    return
  end
  io.write([[
rime-cli.lua - Rime 配方管理器 (Lua)

用法: rime-cli.lua [全局選項] <命令> [命令選項] [參數]

命令:
  add [方案...]                 加入輸入方案列表
  build                         構建輸入法固件
  deploy                        部署輸入法固件到目標位置
  download [-s] [配方...]       下載配方包與其傳遞依賴
  env [變量...]                 查詢工作區場地變量與已探測前端
  get [tag]                     更新引擎庫
  install [選項] [配方...]      安裝配方及其依賴並執行配方步驟
  list [-l] [關鍵字...]         列出名錄中的配方與參數說明
  new [名稱]                    新建配方模板
  patch <config> <key> <value>  配置補丁
  select <schema>               在目標目錄的 user.yaml 中選定當前輸入方案
  test [方案...]                在整備區測試構建好的輸入法數據

全局選項:
  --workspace DIR               工作區根目錄 (默認 ~/.rime)
  --profile NAME                選用工作區配置檔
  --download-dir DIR            配方包下載緩存目錄
  --source-dir DIR              編譯期源文件目錄
  --staging-dir DIR             運行時產物整備目錄
  --target-dir DIR              部署目標目錄
  --frontend NAME               目標輸入法前端
  -q, --quiet                   靜默模式
  -v, --verbose                 詳細日誌 (可重複)
  -h, --help                    顯示此幫助
  -V, --version                 顯示版本

install 選項:
  --no-download                 跳過下載, 直接從本地緩存安裝
  --dry-run                     僅展開並預覽執行計劃
  -s, --select                  打開交互式配方選單
  --build                       安裝完畢後構建
  --deploy                      安裝完畢後構建、測試並部署

download/install/get 選項:
  -h, --host HOST               倉庫域名 (這些命令使用 --help 查看幫助)
  -p, --proxy URL               代理服務器地址
  -t, --token TOKEN             token 令牌
]])
end

local function parse_args(argv)
  local positional = {}
  local index = 1
  local stop_options = false
  local command
  local seen = {}

  local value_options = {
    workspace = 'workspace',
    profile = 'profile',
    ['download-dir'] = 'download_dir',
    ['source-dir'] = 'source_dir',
    ['staging-dir'] = 'staging_dir',
    ['target-dir'] = 'target_dir',
    frontend = 'frontend',
    host = 'host',
    proxy = 'proxy',
    token = 'token',
  }

  local bool_options = {
    quiet = 'quiet',
    verbose = 'verbose',
    ['no-download'] = 'no_download',
    ['dry-run'] = 'dry_run',
    select = 'select',
    build = 'build',
    deploy = 'deploy',
    long = 'long',
    help = 'help',
    version = 'version',
  }

  local function take_value(name, inline)
    if inline ~= nil then return inline end
    index = index + 1
    if index > #argv or (argv[index]:sub(1, 1) == '-' and argv[index] ~= '-') then
      fail('選項 --' .. name .. ' 需要參數')
    end
    return argv[index]
  end

  local function set_option(name, inline)
    local key = value_options[name] or bool_options[name]
    local scope = option_scope[name]
    if key == nil or (scope and not scope[command]) then
      fail('未知選項: --' .. name)
    end
    if seen[name] and name ~= 'verbose' then
      fail('選項不可重複: --' .. name)
    end
    seen[name] = true
    if value_options[name] then
      flags[key] = take_value(name, inline)
    elseif inline ~= nil then
      fail('選項 --' .. name .. ' 不接受參數')
    elseif name == 'verbose' then
      flags.verbose = flags.verbose + 1
    else
      flags[key] = true
    end
  end

  while index <= #argv do
    local argument = argv[index]
    if not stop_options and argument == '--' then
      stop_options = true
    elseif not stop_options and argument:sub(1, 2) == '--' then
      local name, inline = argument:match('^%-%-([^=]+)=(.*)$')
      if name == nil then name = argument:sub(3) end
      set_option(name, inline)
    elseif not stop_options and argument:match('^%-[^-]') then
      local position = 2
      while position <= #argument do
        local char = argument:sub(position, position)
        local short = { q = 'quiet', v = 'verbose', l = 'long', s = 'select',
          h = option_scope.host[command] and 'host' or 'help',
          p = 'proxy', t = 'token', V = 'version' }
        local name = short[char]
        if name == nil then fail('未知短選項: -' .. char) end
        if value_options[name] then
          local inline = argument:sub(position + 1)
          if inline == '' then inline = nil
          elseif inline:sub(1, 1) == '=' then inline = inline:sub(2) end
          set_option(name, inline)
          position = #argument
        else
          set_option(name)
        end
        if flags.help or flags.version then return command, positional end
        position = position + 1
      end
    else
      if command == nil then
        command = argument
        if commands[command] == nil and command ~= 'help' then
          fail('未知命令: ' .. command .. ' (執行 --help 查看可用命令)')
        end
      else
        positional[#positional + 1] = argument
      end
    end
    if flags.help or flags.version then return command, positional end
    index = index + 1
  end

  return command, positional
end

local function log_filter()
  local rust_log = os.getenv('RUST_LOG')
  if rust_log ~= nil and rust_log ~= '' then return rust_log end
  if flags.quiet then return 'error' end
  if flags.verbose == 0 then return 'warn,rime=info,rime_plum=info' end
  if flags.verbose == 1 then return 'warn,rime=debug,rime_plum=debug' end
  return 'debug'
end

local function run(argv)
  local command, positional = parse_args(argv)
  if flags.version then
    io.write('rime-cli.lua 0.1.1\n')
    return
  end
  if command == 'help' then
    if #positional > 1 or (positional[1] and not commands[positional[1]]) then
      fail('未知幫助命令: ' .. table.concat(positional, ' '))
    end
    usage(positional[1])
    return
  end
  if flags.help then
    usage(command)
    return
  end
  if command == nil then
    fail('用法: rime-cli.lua [全局選項] <命令> [命令選項] [參數] (執行 --help 查看可用命令)')
  end
  local arity = { build = { 0, 0 }, deploy = { 0, 0 }, get = { 0, 1 },
    new = { 0, 1 }, patch = { 3, 3 }, select = { 1, 1 } }
  local bounds = arity[command]
  if bounds and (#positional < bounds[1] or #positional > bounds[2]) then
    fail('用法: rime-cli.lua ' .. command .. ' ' .. command_args[command])
  end
  if flags.quiet and flags.verbose > 0 then
    fail('--quiet 與 --verbose 不能同時使用')
  end

  local handler = commands[command]
  if handler == nil then
    fail('未知命令: ' .. command .. ' (執行 --help 查看可用命令)')
  end
  if type(plum.init_logging) == 'function' then
    plum.init_logging(log_filter())
  end
  handler(positional)
end

local function clean_error(message)
  if type(message) ~= 'string' then return tostring(message) end
  local position = message:find('\nstack traceback:', 1, true)
  if position ~= nil then return message:sub(1, position - 1) end
  return message
end

local function restore_console_codepage()
  if console_codepage ~= nil and type(set_console_codepage) == 'function' then
    set_console_codepage(console_codepage)
  end
end

local ok, err = xpcall(function()
  run(arg or {})
end, clean_error)

if not ok then
  io.stderr:write('錯誤: ' .. tostring(err) .. '\n')
  restore_console_codepage()
  os.exit(1)
end

restore_console_codepage()
