-- Run with lua or luajit; no native engine or user data is needed.
local file = assert(io.open('rime_api_console.lua', 'rb'))
local source = file:read('*a'):gsub('^#![^\n]*\n', '\n')
file:close()

local function run(inputs, process)
  local output, events, pending = {}, {}, nil
  local api = setmetatable({}, {__index = function() return function() end end})
  api.create_session = function() return {str = '1'} end
  api.select_schema = function() return true end
  api.get_current_schema = function() return 'test' end
  api.process_key = function(_, _, code, mask)
    events[#events + 1] = {code, mask}
    local handled, text = process(code, mask)
    pending = text
    return handled
  end
  api.get_commit = function(_, _, commit)
    commit.text = pending
    pending = nil
    return commit.text ~= nil
  end
  api.get_context = function(_, _, context)
    context.composition = {length = 0}
    context.menu = {num_candidates = 0}
    return true
  end
  local input_index = 0
  local env = setmetatable({
    arg = {}, os = setmetatable({mkdir = function() end}, {__index = os}),
    RimeApi = function() return api end,
    RimeTraits = function() return {} end,
    RimeCommit = function() return {} end,
    RimeContext = function() return {} end,
    RimeStatus = function() return {} end,
    set_console_codepage = function() end,
    require = function(name)
      if name == 'rimeapi_completion' then return {build = function() return {} end} end
      return require(name)
    end,
    readline = function()
      input_index = input_index + 1
      return inputs[input_index]
    end,
    print = function(...)
      local parts = {}
      for i = 1, select('#', ...) do parts[i] = tostring(select(i, ...)) end
      output[#output + 1] = table.concat(parts, '\t')
    end,
  }, {__index = _G})
  local chunk
  if setfenv then
    chunk = setfenv(assert(loadstring(source, '@rime_api_console.lua')), env)
  else
    chunk = assert(load(source, '@rime_api_console.lua', 't', env))
  end
  chunk()
  local messages = {}
  for _, line in ipairs(output) do
    if line:match('^Commit text:') or line:match('^Unhandled key') or
        line:match('^Unknown ') or line:match('^Invalid key sequence:') then
      messages[#messages + 1] = line
    end
  end
  return messages, events
end

local messages, events = run({'d', '1'}, function(code)
  if code == string.byte('d') then return true end
  return false, 'candidate'
end)
assert(table.concat(messages, '\n') ==
  'Commit text:\tcandidate\nUnhandled key (would forward):\t1')
assert(#events == 2)

messages = run({'12'}, function(code)
  if code == string.byte('1') then return false end
  return true, 'second'
end)
assert(table.concat(messages, '\n') ==
  'Unhandled key (would forward):\t1\nCommit text:\tsecond')

messages = run({'1'}, function() return true, 'selected' end)
assert(#messages == 1 and messages[1] == 'Commit text:\tselected')

messages, events = run({'{Left}{Control+c}{Release+Control+c}{space} '}, function() return false end)
assert(#events == 5 and #messages == 5)
assert(events[1][1] == 0xff51 and events[1][2] == 0)
assert(events[2][1] == string.byte('c') and events[2][2] == 4)
assert(events[3][2] == 1073741828)
assert(events[4][1] == 32 and events[5][1] == 32)
assert(messages[2] == 'Unhandled key (would forward):\t{Control+c}')
assert(messages[3] == 'Unhandled key (would forward):\t{Release+Control+c}')
assert(messages[5] == 'Unhandled key (would forward):\t{space}')

messages, events = run({'{Control+Control+Shift+A}{KP_Next}{F35}{Greek_alpha}'}, function() return true end)
assert(#messages == 0 and #events == 4)
assert(events[1][1] == string.byte('A') and events[1][2] == 5)
assert(events[2][1] == 0xff9b and events[3][1] == 0xffe0 and events[4][1] == 0x07e1)

messages, events = run({'{braceleft}{braceright}{{}}{'}, function() return false end)
assert(#events == 5 and events[1][1] == 123 and events[2][1] == 125)
assert(events[3][1] == 123 and events[4][1] == 125 and events[5][1] == 123)

for _, input in ipairs({'d{bogus}', 'd{Ctrl+c}', 'd{}', 'd{Left', 'd{Control+}', 'd{VoidSymbol}'}) do
  messages, events = run({input}, function() error('invalid sequence must not process any key') end)
  assert(#events == 0 and #messages == 1, input)
end

print('Console commit, unhandled-key, and key-notation regressions passed')
