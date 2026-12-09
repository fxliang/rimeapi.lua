-- End-to-end test for the rimeplum Lua binding.
--
-- Run from the repository root so that ./?.so resolves the native module:
--   LUA_CPATH='./?.so' lua5.4 tests/rimeplum_test.lua
--   LUA_CPATH='./?.so' luajit tests/rimeplum_test.lua

local plum = require('rimeplum')

local function assert_eq(actual, expected, label)
  if actual ~= expected then
    error(('%s: expected %s, got %s'):format(label, tostring(expected), tostring(actual)), 2)
  end
end

local function assert_true(value, label)
  if not value then
    error(label .. ': expected truthy value', 2)
  end
end

local function shell_quote(path)
  return "'" .. path:gsub("'", "'\\''") .. "'"
end

local function mkdir_p(path)
  local ok = os.execute('mkdir -p ' .. shell_quote(path))
  if ok ~= true and ok ~= 0 then
    error('mkdir failed: ' .. path)
  end
end

local function write_file(path, content)
  local file = assert(io.open(path, 'wb'))
  file:write(content)
  file:close()
end

local function read_file(path)
  local file = assert(io.open(path, 'rb'))
  local content = file:read('*a')
  file:close()
  return content
end

local function exists(path)
  local file = io.open(path, 'rb')
  if file then
    file:close()
    return true
  end
  return false
end

-- API surface ---------------------------------------------------------------
assert_eq(type(plum.version), 'string', 'version')
assert_true(plum.capabilities.recipe_management, 'capabilities.recipe_management')
assert_eq(plum.capabilities.embedded_engine, false, 'capabilities.embedded_engine')

local recipe = plum.parse_recipe('rime/plum@main')
assert_eq(recipe.owner, 'rime', 'parse_recipe.owner')
assert_eq(recipe.name, 'plum', 'parse_recipe.name')
assert_eq(recipe.version, 'main', 'parse_recipe.version')

local ok, err = pcall(plum.parse_recipe, 'not-a-recipe')
assert_eq(ok, false, 'parse_recipe rejects invalid input')
assert_true(tostring(err):find('owner/repo', 1, true) ~= nil, 'parse_recipe error message')

-- Built-in catalog works without network ------------------------------------
local catalog = plum.catalog({ no_download = true })
assert_true(#catalog.entries > 0, 'catalog has built-in entries')
local found_preset = false
for _, entry in ipairs(catalog.entries) do
  if entry.id == 'preset' then
    found_preset = true
    assert_eq(entry.category, 'set', 'preset category')
  end
end
assert_true(found_preset, 'catalog contains :preset')

-- Fixture -------------------------------------------------------------------
local base = os.tmpname()
os.remove(base)
mkdir_p(base)
local ws = base .. '/ws'
local local_dir = base .. '/local'
local target = base .. '/target'

mkdir_p(ws .. '/pkg/rime/rime-prelude')
write_file(ws .. '/pkg/rime/rime-prelude/default.yaml', 'schema_list: []\n')

mkdir_p(local_dir .. '/opencc')
mkdir_p(local_dir .. '/lua')
write_file(local_dir .. '/recipe.toml', [[
[recipe]
id = "my-local"
name = "test"
dependencies = ["prelude"]
]])
write_file(local_dir .. '/my_local.schema.yaml', 'schema:\n  schema_id: my_local\n')
write_file(local_dir .. '/opencc/custom.json', '{}\n')
write_file(local_dir .. '/lua/helper.lua', 'return {}\n')
write_file(local_dir .. '/engine.recipe.toml', [=[
[recipe]
id = "engine"
dependencies = ["."]

[params]
schema = { default = "my_local" }

[[steps]]
add = ["my_local"]

[[steps]]
patch = { config = "{schema}", key = "__include", value = "x" }

[[steps]]
select = "{schema}"
]=])

local options = {
  workspace = ws,
  local_dir = local_dir,
  no_download = true,
}

-- Dry run does not touch the workspace --------------------------------------
local dry = plum.install({
  workspace = ws,
  local_dir = local_dir,
  recipes = { '.' },
  no_download = true,
  dry_run = true,
})
assert_eq(dry.updated_files, 0, 'dry run updates nothing')
assert_eq(#dry.actions, 2, 'dry run expands dependency and recipe')
assert_eq(exists(ws .. '/src/default.yaml'), false, 'dry run writes no source')

-- Install splits sources and runtime assets --------------------------------
local installed = plum.install({
  workspace = ws,
  local_dir = local_dir,
  recipes = { '.' },
  no_download = true,
})
assert_eq(installed.updated_files, 4, 'install updated files')
assert_eq(#installed.pending, 0, 'install has no pending actions')
assert_true(exists(ws .. '/src/default.yaml'), 'dependency installed to src')
assert_true(exists(ws .. '/src/my_local.schema.yaml'), 'schema installed to src')
assert_true(exists(ws .. '/stage/opencc/custom.json'), 'assets installed to stage')
assert_true(exists(ws .. '/stage/lua/helper.lua'), 'lua assets installed to stage')
assert_eq(exists(ws .. '/src/recipe.toml'), false, 'recipe metadata is not installed')

-- Engine actions are rejected before any writes ----------------------------
mkdir_p(base .. '/engine-ws/pkg/rime/rime-prelude')
write_file(base .. '/engine-ws/pkg/rime/rime-prelude/default.yaml', 'schema_list: []\n')
local ok_engine, err_engine = pcall(plum.install, {
  workspace = base .. '/engine-ws',
  local_dir = local_dir,
  recipes = { ':engine' },
  no_download = true,
})
assert_eq(ok_engine, false, 'engine actions require explicit deferral')
assert_true(tostring(err_engine):find('引擎動作', 1, true) ~= nil, 'engine action error')
assert_eq(exists(base .. '/engine-ws/src/default.yaml'), false, 'rejected plan writes no files')

local deferred = plum.install({
  workspace = base .. '/engine-ws',
  local_dir = local_dir,
  recipes = { ':engine' },
  no_download = true,
  defer_engine_actions = true,
})
assert_eq(deferred.updated_files, 4, 'deferred install still installs files')
assert_eq(#deferred.pending, 3, 'deferred install returns engine actions')
assert_eq(deferred.pending[1].kind, 'add', 'pending add')
assert_eq(deferred.pending[2].kind, 'patch', 'pending patch')
assert_eq(deferred.pending[3].kind, 'select', 'pending select')

-- Deploy protects user runtime state ---------------------------------------
mkdir_p(ws .. '/stage/build')
write_file(ws .. '/stage/build/default.yaml', 'schema_list: []\n')
write_file(ws .. '/stage/user.yaml', 'var:\n  selected: stale\n')
mkdir_p(ws .. '/stage/luna.userdb')
write_file(ws .. '/stage/luna.userdb/CURRENT', 'STALE\n')

mkdir_p(target .. '/luna.userdb')
write_file(target .. '/user.yaml', 'var:\n  selected: mine\n')
write_file(target .. '/luna.userdb/CURRENT', 'MINE\n')

local deployed = plum.deploy({ workspace = ws, target_dir = target })
assert_eq(deployed.target, target, 'deploy target')
assert_true(exists(target .. '/build/default.yaml'), 'deploy copies build output')
assert_eq(read_file(target .. '/user.yaml'), 'var:\n  selected: mine\n', 'deploy keeps user.yaml')
assert_eq(read_file(target .. '/luna.userdb/CURRENT'), 'MINE\n', 'deploy keeps userdb')

local resolved_target = plum.target({ workspace = ws, target_dir = target })
assert_eq(resolved_target.path, target, 'target resolution')

os.execute('rm -rf ' .. shell_quote(base))
print('rimeplum test passed')
