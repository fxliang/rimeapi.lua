-- Exercise Windows script paths on every host without loading librime.
local file = assert(io.open('schema_tester.lua', 'rb'))
local source = file:read('*a')
file:close()
local resolver = assert(source:match('(local function script_path%(%)\n.-\nend)\n'))
local cases = {
  {'E:\\Dev\\rimeapi.lua\\schema_tester.lua', 'E:\\Dev\\rimeapi.lua\\'},
  {'E:\\Dev with spaces\\schema_tester.lua', 'E:\\Dev with spaces\\'},
  {'\\\\server\\share\\app\\schema_tester.lua', '\\\\server\\share\\app\\'},
  {'E:/Dev/app/../schema_tester.lua', 'E:\\Dev\\'},
}
for _, case in ipairs(cases) do
  local env = setmetatable({
    package = {config = '\\'},
    debug = {getinfo = function() return {source = '@' .. case[1]} end},
  }, {__index = _G})
  local chunk
  if setfenv then
    chunk = assert(loadstring(resolver .. '\nreturn script_path()'))
    setfenv(chunk, env)
  else
    chunk = assert(load(resolver .. '\nreturn script_path()', 'path-test', 't', env))
  end
  assert(chunk() == case[2], case[1] .. ': ' .. chunk())
end
print('schema_tester: Windows drive/space/UNC script paths passed (verbatim conversion belongs to Rust)')
