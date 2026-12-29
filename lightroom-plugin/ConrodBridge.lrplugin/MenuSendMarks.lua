-- Library > Plug-in Extras > Send my stars and flags to Conrod
local LrPathUtils = import 'LrPathUtils'
local path = LrPathUtils.child(_PLUGIN.path, 'Loader.lua')
local chunk, problem = loadfile(path)
local Loader = chunk and chunk()
if not Loader then
  local LrDialogs = import 'LrDialogs'
  local factory = import('LrView').osFactory()
  import('LrTasks').startAsyncTask(function()
    local answer = LrDialogs.presentModalDialog({
      title = 'Conrod',
      contents = factory:static_text {
        title = 'Conrod could not start. Restart Lightroom and try again. '
          .. 'If it keeps happening, install the plug-in again from Conrod.',
        width = 420,
        height_in_lines = 3,
      },
      actionVerb = 'OK',
      cancelVerb = '< exclude >',
      otherVerb = 'Details',
    })
    if answer == 'other' then
      LrDialogs.message('Details', path .. ': ' .. tostring(problem or 'no result'), 'info')
    end
  end)
  return
end
Loader.run('send')
