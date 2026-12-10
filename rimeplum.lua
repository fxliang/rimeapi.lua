-- rimeplum: Lua binding for the rime-plum recipe manager (Rust implementation).
--
-- Lua 5.4 and LuaJIT use different ABIs, so the native modules are built and
-- named separately: rimeplum_lua.so and rimeplum_luajit.so.
local native = type(jit) == 'table' and 'rimeplum_luajit' or 'rimeplum_lua'
local source = debug.getinfo(1, 'S').source
if source:sub(1, 1) == '@' then
  local directory = source:sub(2):match('^(.*[/\\])') or './'
  local sep = package.config:sub(1, 1)
  -- 平台优先: Windows 先找 dll, macOS 先找 dylib, 其余先找 so
  local exts
  if sep == '\\' then
    exts = { 'dll', 'so', 'dylib' }
  elseif (type(jit) == 'table' and jit.os == 'OSX') or (os.getenv('OSTYPE') or ''):match('^darwin') then
    exts = { 'dylib', 'so', 'dll' }
  else
    exts = { 'so', 'dylib', 'dll' }
  end
  local patterns = {}
  for _, ext in ipairs(exts) do
    patterns[#patterns + 1] = directory .. '?.' .. ext
  end
  package.cpath = table.concat(patterns, ';') .. ';' .. package.cpath
end
local ok, module = pcall(require, native)
if ok then
  return module
end
error(('rimeplum: unable to load native module %q: %s'):format(native, tostring(module)), 0)
