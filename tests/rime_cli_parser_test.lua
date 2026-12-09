-- Run from the project root: ./lua tests/rime_cli_parser_test.lua
-- Load only the parser/dispatch section with inert handlers. No native modules,
-- environment configuration, filesystem writes, or engine calls are involved.
local file = assert(io.open('rime-cli.lua', 'rb'))
local source = file:read('*a')
file:close()
local start = assert(source:find('local commands = {', 1, true))
local finish = assert(source:find('local function clean_error', start, true))
local parser = source:sub(start, finish - 1) .. '\nreturn run\n'
local names = { 'add', 'build', 'deploy', 'download', 'env', 'get',
  'install', 'list', 'new', 'patch', 'select', 'test' }
local count = 0

local function run(args)
  local result = { output = '', flags = { verbose = 0 } }
  local env = setmetatable({
    flags = result.flags,
    fail = function(message) error(message, 0) end,
    io = { write = function(text) result.output = result.output .. text end },
    os = { getenv = function() return nil end },
    plum = { init_logging = function() result.logging = true end },
  }, { __index = _G })
  for _, name in ipairs(names) do
    env['cmd_' .. name] = function(positional)
      result.command, result.positional = name, positional
    end
  end
  local chunk
  if setfenv then
    chunk = assert(loadstring(parser, '@rime-cli-parser'))
    setfenv(chunk, env)
  else
    chunk = assert(load(parser, '@rime-cli-parser', 't', env))
  end
  result.ok, result.error = pcall(chunk(), args)
  count = count + 1
  return result
end

local function reject(args)
  local result = run(args)
  assert(not result.ok, 'unexpected success: ' .. table.concat(args, ' '))
  assert(not result.command and not result.logging, 'invalid input reached dispatch')
end

local scopes = {
  ['--dry-run'] = { install = true }, ['--no-download'] = { install = true },
  ['--build'] = { install = true }, ['--deploy'] = { install = true },
  ['-s'] = { download = true, install = true }, ['-l'] = { list = true },
  ['--host=example.org'] = { download = true, install = true, get = true },
  ['-p=proxy'] = { download = true, install = true, get = true },
  ['-t=secret'] = { download = true, install = true, get = true },
}
for option, scope in pairs(scopes) do
  reject({ option, 'install' })
  for _, name in ipairs(names) do
    local args = { name, option }
    if name == 'patch' then args = { name, option, 'config', 'key', 'value' }
    elseif name == 'select' then args = { name, option, 'schema' } end
    if scope[name] then assert(run(args).ok) else reject(args) end
  end
end

for _, name in ipairs({ 'build', 'deploy', 'get', 'new', 'patch', 'select' }) do
  local maximum = ({ build = 0, deploy = 0, get = 1, new = 1, patch = 3, select = 1 })[name]
  local args = { name }
  for _ = 1, maximum do args[#args + 1] = 'value' end
  assert(run(args).command == name)
  args[#args + 1] = 'extra'
  reject(args)
end
reject({ 'patch', 'config', 'key' })
reject({ 'select' })
reject({})
reject({ '--quiet' })
reject({ 'help', 'unknown' })
reject({ 'help', 'install', 'extra' })
reject({ 'unknown', '--help' })
reject({ 'install', '-h' })
reject({ 'install', '-Hhost' })
reject({ 'install', '--host', '--dry-run' })
reject({ 'install', '-p', '-q' })
reject({ '--workspace', '--help' })
reject({ 'install', '--dry-run=true' })
reject({ 'install', '--dry-run', '--dry-run' })
reject({ 'install', '-hhost', '--host=other' })
reject({ 'list', '-ll' })
reject({ '-q', 'build', '--quiet' })
reject({ '--workspace=a', 'build', '--workspace=b' })
reject({ 'build', '-qv' })

for _, args in ipairs({ { '-h' }, { '--help' }, { 'help' },
    { 'help', 'install' }, { 'install', '--help' }, { 'patch', '-h' } }) do
  local result = run(args)
  assert(result.ok and result.output ~= '' and not result.command and not result.logging)
end
local help = run({ 'install', '--help' }).output
assert(help:find('install [OPTIONS]', 1, true) and help:find('-h, --host', 1, true))
assert(not run({ 'build', '--help' }).output:find('--dry-run', 1, true))
for _, args in ipairs({ { '-V' }, { '--version' }, { 'install', '-V' } }) do
  local result = run(args)
  assert(result.ok and result.output:find('0.1.1', 1, true) and not result.logging)
end
for _, option in ipairs({ '-h=host', '-hhost', '--host=host' }) do
  local result = run({ 'download', option })
  assert(result.ok and result.flags.host == 'host')
end
local result = run({ '--workspace=path', '-v', 'install', '-vvp=proxy', '-t=token', '-h', 'host', 'recipe' })
assert(result.ok and result.flags.verbose == 3 and result.flags.workspace == 'path')
assert(result.flags.proxy == 'proxy' and result.flags.token == 'token' and result.flags.host == 'host')
assert(result.positional[1] == 'recipe')
result = run({ 'patch', '--', 'config', 'key', '--flag-value' })
assert(result.ok and result.positional[3] == '--flag-value')
result = run({ 'install', '--host=-host', '--', '-recipe', '--dry-run' })
assert(result.ok and result.flags.host == '-host' and not result.flags.dry_run)
assert(#result.positional == 2)
for _, name in ipairs({ 'add', 'download', 'env', 'install', 'list', 'test' }) do
  assert(run({ name }).ok)
  assert(run({ name, 'one', 'two', 'three', 'four' }).ok)
end
print(string.format('ok - %d isolated CLI parser cases', count))
