-- Runner.lua -- starts an action in its own task and reports anything
-- unexpected in plain words, with the cause behind Details.

local use = ...
local LrFunctionContext = import 'LrFunctionContext'
local LrTasks = import 'LrTasks'
local Text = use 'Text'
local Ui = use 'Ui'
local Util = use 'Util'
local Write = use 'Write'

local Runner = {}

local ACTIONS = {
  window = { name = Text.name.windowItem,
    run = function(context) use('Window').open(context) end },
  cull = { name = Text.name.cull,
    run = function(context) use('Actions').cull(context) end },
  results = { name = Text.name.resultsItem,
    run = function(context) use('Actions').getResults(context) end },
  preset = { name = Text.name.presetItem,
    run = function(context) use('Actions').applyPreset(context) end },
  show = { name = Text.name.showItem,
    run = function(context) use('Actions').showPhoto(context) end },
  send = { name = Text.name.send,
    run = function(context) use('Actions').sendMarks(context) end },
}

function Runner.names()
  local names = {}
  for key, action in pairs(ACTIONS) do
    names[key] = action.name
  end
  return names
end

function Runner.run(key)
  local action = ACTIONS[key]
  if not action then
    error('unknown action ' .. tostring(key), 0)
  end
  LrTasks.startAsyncTask(function()
    LrFunctionContext.callWithContext(action.name, function(context)
      Runner.protect(action.run, context)
    end)
  end, action.name)
end

-- Runs work(context). Anything unexpected is said in plain words, with the
-- cause behind Details, and whether any photo was changed before it stopped.
function Runner.protect(work, context)
  Write.executed = 0
  local ok, problem = Util.pcall(work, context)
  if ok then
    return true
  end
  local cause = tostring(problem)
  if cause:find('%.lua could not be loaded') or cause:find('%.lua failed to start') then
    Ui.problem(Text.couldNotStart, cause)
  else
    local changed = Write.executed > 0 and Text.stoppedWithChanges or nil
    Ui.problem(Text.somethingWrong(changed), cause)
  end
  return false
end

return Runner
