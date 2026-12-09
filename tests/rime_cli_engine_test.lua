-- Isolated engine regression tests; no native engine or user directory access.
local file = assert(io.open('rime-cli.lua', 'rb'))
local source = file:read('*a'):gsub('\r\n', '\n')
file:close()
local section = assert(source:match('(local function new_traits.-)\n%-%- %-+\n%-%- '))
local helpers = assert(source:match('(local function mkdir_p.-)\nlocal function file_exists'))
local compile = loadstring or load
local factory = assert(compile([[
return function(env)
local plum, io = env.plum, env.io
local flags = {quiet = true, verbose = 0}
local engine_traits = {user_data_dir = '/isolated/source'}
local RimeApi = function() return env.api end
local RimeTraits, RimeConfig, RimeSchemaList = function() return {} end,
  function() return {} end, function() return {} end
local RimeLeversApi = function() return env.api end
local _G = {RimeConfigIterator = function() return {} end}
local function ensure_engine() end
local function fail(err) error(err, 0) end
local function info() end
local function join(a, b) return a .. '/' .. b end
local function file_exists(path) return env.files[path] ~= nil end
local function workspace_paths() return {source_dir = '/isolated/source'} end
]] .. helpers .. section .. [[
return {add = engine_add, patch = engine_patch, test = engine_test,
  build = engine_build, select = engine_select, setup = engine_setup}
end
]]))()

local function fixture()
  local env = {files = {
    ['/stage/build/default.yaml'] = 'map',
    ['/stage/build/plain.schema.yaml'] = 'map',
  }, events = {}, writes = 0}
  local function event(name) env.events[#env.events + 1] = name end
  env.io = {open = function(path)
    local text = env.files[path]
    if not text then return nil, 'missing', 2 end
    return {read = function() return text end, close = function() end,
      seek = function() return #text end}
  end}
  env.plum = {
    tempdir = function() event('tempdir'); return '/isolated/temp' end,
    mkdir = function() event('mkdir'); return true end,
    remove = function(path) assert(path == '/isolated/temp'); event('remove'); return true end,
  }
  local api = {}
  env.api = api
  for _, name in ipairs({'setup', 'initialize', 'deployer_initialize', 'finalize',
    'config_close', 'config_end', 'free_schema_list', 'destroy_session',
    'clear_composition', 'custom_settings_destroy'}) do
    api[name] = function() event(name); return true end
  end
  api.deploy = function() error('deploy exception') end
  api.config_load_string = function(_, _, text) return text ~= 'malformed' end
  api.config_begin_map = function() return true end
  api.user_config_open = function() event('open'); return true end
  api.schema_open = function() return true end
  api.config_list_size = function(_, _, key)
    if key == 'translator/packs' then return #(env.packs or {}) end
    return key == 'engine/translators' and (env.dictionary and 1 or 0) or 0
  end
  api.config_get_cstring = function(_, _, key)
    if key == 'schema/schema_id' then return 'plain' end
    if key == 'engine/translators/@0' then return 'table_translator' end
    if key == 'translator/dictionary' then return env.dictionary end
    if key == 'translator/prism' then return env.prism end
    local pack = key:match('^translator/packs/@(%d+)$')
    if pack then return env.packs[tonumber(pack) + 1] end
  end
  api.config_set_string = function() env.writes = env.writes + 1; return true end
  api.create_session = function() return {id = 1} end
  api.get_schema_list = function(_, list) list.list = env.schemas or {}; return true end
  api.select_schema = function() event('select'); return true end
  api.simulate_key_sequence = function() return true end
  api.custom_settings_init = function() return {} end
  api.load_settings = function() return false end
  api.customize_item = function() event('customize'); return true end
  api.save_settings = function() return true end
  return env, factory(env)
end

local count = 0
local function check(name, body)
  body()
  count = count + 1
  print('ok - ' .. name)
end
local function fails(fn, pattern)
  local ok, err = pcall(fn)
  assert(not ok and tostring(err):find(pattern, 1, true), tostring(err))
end
local function cleaned(env)
  assert(env.events[#env.events] == 'remove')
  assert(table.concat(env.events, ','):find('destroy_session,finalize,remove', 1, true))
end

check('add deduplicates repeated arguments', function()
  local env, engine = fixture()
  engine.add({'plain', 'plain'})
  assert(env.writes == 1)
end)
check('malformed existing custom config remains untouched', function()
  for _, command in ipairs({'add', 'patch'}) do
    local env, engine = fixture()
    env.files['/isolated/source/default.custom.yaml'] = 'malformed'
    fails(function()
      if command == 'add' then engine.add({'plain'}) else engine.patch('default', 'x', '1') end
    end, 'Invalid YAML')
    assert(env.writes == 0)
    assert(not table.concat(env.events, ','):find('customize', 1, true))
  end
end)
check('setter failure closes config and finalizes', function()
  local env, engine = fixture()
  env.api.config_set_string = function() return false end
  fails(function() engine.add({'plain'}) end, 'Cannot add schema')
  assert(table.concat(env.events, ','):find('config_close,finalize', 1, true))
end)
check('deploy exception finalizes', function()
  local env, engine = fixture()
  fails(engine.build, 'deploy exception')
  assert(env.events[#env.events] == 'finalize')
end)
check('empty and failed enumeration reject and clean up', function()
  for _, failed in ipairs({false, true}) do
    local env, engine = fixture()
    if failed then env.api.get_schema_list = function() return false end end
    fails(function() engine.test('/stage', {}) end, failed and 'Cannot enumerate' or 'No schemas')
    cleaned(env)
  end
end)
check('nonexistent schema is rejected before select', function()
  local env, engine = fixture()
  fails(function() engine.test('/stage', {'missing'}) end, 'Cannot read config')
  assert(not table.concat(env.events, ','):find('select', 1, true))
  cleaned(env)
end)
check('schema without dictionary or candidates can pass', function()
  local env, engine = fixture()
  engine.test('/stage', {'plain'})
  cleaned(env)
end)
check('required dictionary artifacts checked', function()
  local env, engine = fixture()
  env.dictionary = 'words'
  fails(function() engine.test('/stage', {'plain'}) end, 'Missing dictionary artifact')
  cleaned(env)
end)
check('optional missing packs do not reject a usable dictionary', function()
  local env, engine = fixture()
  env.dictionary, env.packs = 'words', {'optional_missing'}
  env.files['/stage/build/words.table.bin'] = 'table'
  env.files['/stage/build/words.prism.bin'] = 'prism'
  engine.test('/stage', {'plain'})
  cleaned(env)
end)
check('primary table and custom prism must exist and be nonempty', function()
  for _, artifact in ipairs({'words.table.bin', 'custom.prism.bin'}) do
    for _, empty in ipairs({false, true}) do
      local env, engine = fixture()
      env.dictionary, env.prism = 'words', 'custom'
      env.files['/stage/build/words.table.bin'] = 'table'
      env.files['/stage/build/custom.prism.bin'] = 'prism'
      env.files['/stage/build/' .. artifact] = empty and '' or nil
      fails(function() engine.test('/stage', {'plain'}) end,
        (empty and 'Empty' or 'Missing') .. ' dictionary artifact: ' .. artifact)
      cleaned(env)
    end
  end
  local env, engine = fixture()
  env.dictionary, env.prism = 'words', 'custom'
  env.files['/stage/build/words.table.bin'] = 'table'
  env.files['/stage/build/custom.prism.bin'] = 'prism'
  engine.test('/stage', {'plain'})
  cleaned(env)
end)
check('mkdir exception removes exclusively created temporary directory', function()
  local env, engine = fixture()
  env.plum.mkdir = function() error('mkdir failed') end
  fails(function() engine.test('/stage', {'plain'}) end, 'mkdir failed')
  assert(table.concat(env.events, ',') == 'tempdir,remove')
end)
check('cleanup exception still finalizes and removes temporary directory', function()
  local env, engine = fixture()
  env.api.destroy_session = function() error('destroy failed') end
  fails(function() engine.test('/stage', {'plain'}) end, 'destroy failed')
  assert(env.events[#env.events - 1] == 'finalize' and env.events[#env.events] == 'remove')
end)
check('failed settings load and save are reported', function()
  local env, engine = fixture()
  env.files['/isolated/source/default.custom.yaml'] = 'map'
  fails(function() engine.patch('default', 'x', '1') end, 'Cannot load custom config')
  env.api.load_settings = function() return true end
  env.api.save_settings = function() return false end
  fails(function() engine.patch('default', 'x', '1') end, 'Cannot save')
end)
print(string.format('%d engine tests passed', count))
