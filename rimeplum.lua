-- rimeplum: Lua binding for the rime-plum recipe manager (Rust implementation).
--
-- Lua 5.4 and LuaJIT use different ABIs, so the native modules are built and
-- named separately: rimeplum_lua.so and rimeplum_luajit.so.
local native = type(jit) == 'table' and 'rimeplum_luajit' or 'rimeplum_lua'
local source = debug.getinfo(1, 'S').source
if source:sub(1, 1) == '@' then
  local directory = source:sub(2):match('^(.*[/\\])') or './'
  package.cpath = directory .. '?.so;' .. directory .. '?.dylib;'
    .. directory .. '?.dll;' .. package.cpath
end
local ok, module = pcall(require, native)
if ok then
  return module
end
error(('rimeplum: unable to load native module %q: %s'):format(native, tostring(module)), 0)
