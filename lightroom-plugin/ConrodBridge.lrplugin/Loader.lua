-- Loader.lua -- loads the plug-in's other files by name.
--
-- dofile hides why a file fails (it reports only the path), so every file is
-- read with loadfile and run on its own: when one cannot load, the cause is
-- kept for the Details button. Menu files load this file first, with loadfile.
-- Files loaded here get Loader.use as their argument:
--   local use = ...
--   local Paths = use 'Paths'

local LrDialogs = import 'LrDialogs'
local LrPathUtils = import 'LrPathUtils'
local LrTasks = import 'LrTasks'
local LrView = import 'LrView'

local Loader = {}

local loaded = {}
local loading = {}

function Loader.path(name)
  return LrPathUtils.child(_PLUGIN.path, name .. '.lua')
end

function Loader.use(name)
  if name == 'Loader' then
    return Loader
  end
  if loaded[name] ~= nil then
    return loaded[name]
  end
  if loading[name] then
    error(string.format('%s.lua needs itself to load first', name), 0)
  end
  local path = Loader.path(name)
  local chunk, problem = loadfile(path)
  if not chunk then
    error(string.format('%s.lua could not be loaded: %s', name, tostring(problem)), 0)
  end
  loading[name] = true
  local ok, module = pcall(chunk, Loader.use)
  loading[name] = nil
  if not ok then
    error(string.format('%s.lua failed to start: %s', name, tostring(module)), 0)
  end
  loaded[name] = module
  return module
end

-- Shows a short message and, behind a Details button, the technical cause in
-- a box the text can be copied from. Needs no other file, so it works even
-- when the rest of the plug-in cannot load.
function Loader.problem(summary, details)
  local factory = LrView.osFactory()
  local answer = LrDialogs.presentModalDialog({
    title = 'Conrod',
    contents = factory:static_text {
      title = summary,
      width = 420,
      height_in_lines = 4,
    },
    actionVerb = 'OK',
    cancelVerb = '< exclude >',
    otherVerb = details and 'Details' or '< exclude >',
  })
  if answer == 'other' and details then
    LrDialogs.presentModalDialog({
      title = 'Details',
      contents = factory:column {
        spacing = factory:control_spacing(),
        factory:static_text { title = 'If you contact the Conrod team, copy this:' },
        factory:edit_field {
          value = tostring(details),
          width_in_chars = 70,
          height_in_lines = 10,
        },
      },
      actionVerb = 'OK',
      cancelVerb = '< exclude >',
    })
  end
end

-- Starts an action in its own task. Menu files call this and nothing else.
function Loader.run(action)
  local ok, problem = pcall(function()
    Loader.use('Runner').run(action)
  end)
  if not ok then
    LrTasks.startAsyncTask(function()
      Loader.problem('Conrod could not start. Restart Lightroom and try again. '
        .. 'If it keeps happening, install the plug-in again from Conrod.', tostring(problem))
    end, 'Conrod')
  end
end

return Loader
