-- Verify compact function labels without loading librime or running deployment.
local file = assert(io.open('schema_tester.lua', 'rb'))
local source = file:read('*a')
file:close()
local helper = assert(source:match('(local get_func_name = function.-)\n  local run_tests = function'))
local paths = {'suite.lua', 'tests/suite.lua', 'E:\\Dev\\suite.lua'}
for _, path in ipairs(paths) do
  local env = setmetatable({
    debug = {getinfo = function()
      return {source = '@' .. path, linedefined = 1, lastlinedefined = 3}
    end},
    io = {open = function(filename)
      assert(filename == path, filename)
      return {
        lines = function()
          local lines = {'local function case_001()', '  return true', 'end'}
          local i = 0
          return function() i = i + 1; return lines[i] end
        end,
        close = function() end,
      }
    end},
  }, {__index = _G})
  local chunk
  if setfenv then
    chunk = assert(loadstring(helper .. '\nreturn get_func_name'))
    setfenv(chunk, env)
  else
    chunk = assert(load(helper .. '\nreturn get_func_name', 'label-test', 't', env))
  end
  local label = chunk()(function() end)
  assert(label == '  case_001@suite.lua:1', label)
end
print('schema_tester: compact function labels passed')
