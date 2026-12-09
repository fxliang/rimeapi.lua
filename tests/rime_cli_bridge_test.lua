-- CLI/bridge integration; all mutable fixtures live in a temporary directory.
local native = require('rimeplum')
local file = assert(io.open('rime-cli.lua', 'rb'))
local source = file:read('*a'):gsub('^#![^\n]*\n', '')
file:close()
local root = native.tempdir('rime-cli-bridge-')
local cwd = root .. '/local'
assert(native.mkdir(cwd))
local function write(path, text)
  local handle = assert(io.open(path, 'wb'))
  assert(handle:write(text))
  handle:close()
end
local catalog_path = cwd .. '/catalog.toml'
local catalog_text = '[recipes.bridge_fixture]\nname = "Local fixture"\ndependencies = []\n'
local count = 0
local function run(args, overrides)
  local output = ''
  local bridge = setmetatable(overrides or {}, { __index = native })
  bridge.current_dir = function() return cwd end
  local argv = { '--workspace', root .. '/workspace', '--target-dir', root .. '/target' }
  for _, value in ipairs(args) do argv[#argv + 1] = value end
  local env = setmetatable({
    arg = argv,
    package = { config = package.config, path = package.path, cpath = package.cpath },
    require = function(name) assert(name == 'rimeplum'); return bridge end,
    os = { getenv = function() return nil end, exit = function(code) error('exit ' .. code) end },
    io = { write = function(text) output = output .. text end,
      stderr = { write = function(_, text) output = output .. text end } },
  }, { __index = _G })
  local chunk
  if setfenv then
    chunk = assert(loadstring(source, '@rime-cli.lua'))
    setfenv(chunk, env)
  else
    chunk = assert(load(source, '@rime-cli.lua', 't', env))
  end
  local ok, err = pcall(chunk)
  return ok, output, err
end
local function check(name, fn)
  fn()
  count = count + 1
  print('ok - ' .. name)
end
local ok, err = pcall(function()
  check('native cwd ignores stale PWD', function()
    local probe = package.config:sub(1, 1) == '\\' and 'cd' or 'pwd -P'
    local handle = assert(io.popen(probe))
    local actual = handle:read('*l')
    handle:close()
    assert(native.current_dir() == actual)
  end)
  check('list includes local catalog', function()
    write(catalog_path, catalog_text)
    local success, output = run({ 'list', 'bridge_fixture' })
    assert(success and output:find('Local fixture', 1, true), output)
  end)
  for _, command in ipairs({ 'install', 'download' }) do
    check(command .. ' passes selected snapshot and preserves dry-run', function()
      write(catalog_path, catalog_text)
      local snapshot, applied
      local args = { command, '--select', 'bridge_fixture' }
      if command == 'install' then args[#args + 1] = '--dry-run' end
      local overrides = {
        select_recipes = function(options)
          assert(options.local_dir == cwd)
          assert(options.dry_run == (command == 'install'))
          assert(options.no_download == false)
          assert(options.filter[1] == 'bridge_fixture')
          snapshot = native.catalog(options).handle
          -- A second catalog load would now fail, proving reuse of the snapshot.
          write(catalog_path, 'invalid = [')
          return { recipes = { ':bridge_fixture' }, catalog = snapshot }
        end,
      }
      overrides[command == 'install' and 'apply' or 'download'] = function(options)
        assert(options.catalog == snapshot and options.local_dir == cwd)
        assert(options.dry_run == (command == 'install'))
        applied = true
        return native[command == 'install' and 'apply' or 'download'](options)
      end
      local success, output = run(args, overrides)
      assert(success and applied, output)
      assert(not io.open(root .. '/workspace/src/default.custom.yaml', 'rb'))
    end)
  end
  check('cancelled selection never applies', function()
    local success = run({ 'install', '-s', '--dry-run' }, {
      select_recipes = function(options)
        assert(options.dry_run)
        return { recipes = {} }
      end,
      apply = function() error('unexpected apply') end,
    })
    assert(success)
  end)
  check('native interactive dry-run uses local catalog and actual cwd', function()
    if package.config:sub(1, 1) == '\\' then
      print('skip - interactive cwd probe requires a POSIX shell')
      return
    end
    assert(native.mkdir(cwd .. '/payload'))
    write(cwd .. '/payload/fixture.yaml', 'fixture: true\n')
    write(catalog_path, '[recipes.bridge_fixture]\nname = "Local fixture"\nsource = "./payload"\n')
    local project = native.current_dir()
    local interpreter = os.getenv('RIMECLI_LUA') or project .. (jit and '/luajit' or '/lua')
    local function quote(text) return "'" .. text:gsub("'", "'\\''") .. "'" end
    local command = 'cd ' .. quote(cwd) .. ' && printf "1\\n" | env PWD=/stale/pwd '
      .. quote(interpreter) .. ' ' .. quote(project .. '/rime-cli.lua')
      .. ' --workspace ' .. quote(root .. '/interactive-workspace')
      .. ' --target-dir ' .. quote(root .. '/target')
      .. ' install --select --dry-run --no-download bridge_fixture 2>&1'
      .. '; printf "\\nEXIT:%s\\n" "$?"'
    local handle = assert(io.popen(command))
    local output = handle:read('*a')
    handle:close()
    assert(output:find('EXIT:0', 1, true), output)
    assert(output:find('Local fixture', 1, true) and output:find('install ', 1, true), output)
    assert(not io.open(root .. '/interactive-workspace/src/fixture.yaml', 'rb'))
  end)
  check('install parses local parameters with actual cwd', function()
    write(catalog_path, catalog_text)
    write(cwd .. '/recipe.toml', '[recipe]\nid = "fixture"\n')
    local parsed, applied
    local success, output = run({ 'install', '--dry-run', '--no-download', 'value=a=b' }, {
      parse_install_args = function(tokens, directory)
        assert(directory == cwd)
        parsed = native.parse_install_args(tokens, directory)
        assert(parsed[1].recipe == '.' and parsed[1].params.value == 'a=b')
        return parsed
      end,
      apply = function(options)
        assert(options.recipes == parsed and options.local_dir == cwd)
        assert(options.dry_run and options.no_download)
        applied = true
        return { actions = {} }
      end,
    })
    assert(success and applied, output)
  end)
  check('new validates empty and unknown profiles before writing', function()
    for _, profile in ipairs({ '', 'missing' }) do
      local validated = false
      local success, output = run({ '--profile=' .. profile, 'new', 'uncreated' }, {
        workspace = function(options)
          assert(options.profile == profile)
          validated = true
          return native.workspace(options)
        end,
        new_recipe = function() error('unexpected template creation') end,
      })
      assert(not success and validated, output)
      assert(not io.open(cwd .. '/uncreated/recipe.toml', 'rb'))
    end
  end)
  check('new validates workspace then uses actual cwd', function()
    local validated = false
    local success, output = run({ 'new', 'created' }, {
      workspace = function(options)
        validated = true
        return native.workspace(options)
      end,
      new_recipe = function(options)
        assert(validated and options.cwd == cwd)
        return native.new_recipe(options)
      end,
    })
    assert(success, output)
    local handle = assert(io.open(cwd .. '/created/recipe.toml', 'rb'))
    handle:close()
  end)
  check('get forwards positional version and network settings', function()
    for _, version in ipairs({ '', '1.2.3' }) do
      local called
      local args = { 'get', '-hhost', '-pproxy', '-ttoken' }
      if version ~= '' then args[#args + 1] = version end
      local success, output = run(args, { get = function(options)
        assert(options.version == (version ~= '' and version or nil))
        assert(options.host == 'host' and options.proxy == 'proxy' and options.token == 'token')
        called = true
      end })
      assert(success and called, output)
    end
  end)
end)
native.remove(root, true)
assert(ok, err)
print(string.format('ok - %d CLI bridge integration cases', count))
