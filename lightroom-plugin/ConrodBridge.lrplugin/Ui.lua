-- Ui.lua -- dialogs, progress and the Details button.

local use = ...
local LrDialogs = import 'LrDialogs'
local LrProgressScope = import 'LrProgressScope'
local LrView = import 'LrView'
local Loader = use 'Loader'
local Text = use 'Text'
local Util = use 'Util'

local Ui = {}

-- A plain sentence. style is 'info', 'warning' or 'critical'.
function Ui.say(text, style)
  LrDialogs.message(Text.name.title, text, style or 'info')
end

-- A problem: one sentence on what happened, what to do and whether any photo
-- changed (the caller writes it), and the technical cause behind Details.
function Ui.problem(summary, details)
  Loader.problem(summary, details)
end

-- Asks before a change. Returns true to go on.
function Ui.confirm(headline, body, actionVerb)
  local answer = LrDialogs.confirm(headline, body, actionVerb or Text.results.apply,
    Text.results.cancel)
  return answer == 'ok'
end

-- A short note that fades by itself, where Lightroom has one.
function Ui.note(text)
  if type(LrDialogs.showBezel) == 'function' then
    local ok = Util.pcall(function() LrDialogs.showBezel(text, 2) end)
    if ok then
      return
    end
  end
  Ui.say(text, 'info')
end

local function nullProgress()
  return {
    isCanceled = function() return false end,
    setPortionComplete = function() end,
    setCaption = function() end,
    setIndeterminate = function() end,
    done = function() end,
  }
end

-- A progress bar that can be cancelled. When Lightroom cannot make one the
-- work simply goes on without it.
function Ui.progress(context, title)
  local ok, scope = Util.pcall(function()
    return LrProgressScope({ title = title, functionContext = context })
  end)
  if ok and type(scope) == 'table' then
    return scope
  end
  return nullProgress()
end

return Ui
