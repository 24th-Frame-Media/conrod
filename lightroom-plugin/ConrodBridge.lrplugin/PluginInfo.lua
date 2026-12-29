-- The Conrod part of File > Plug-in Manager. The work is in Manager.lua.
local LrPathUtils = import 'LrPathUtils'
local path = LrPathUtils.child(_PLUGIN.path, 'Loader.lua')
local chunk, problem = loadfile(path)
local Loader = chunk and chunk()

return {
  sectionsForTopOfDialog = function(factory, props)
    local ok, sections = pcall(function()
      return Loader.use('Manager').sections(factory, props)
    end)
    if ok then
      return sections
    end
    return {
      {
        title = 'Conrod',
        factory:static_text {
          title = 'Conrod could not start. Restart Lightroom and try again. '
            .. 'If it keeps happening, install the plug-in again from Conrod.',
          width_in_chars = 60,
        },
        factory:static_text { title = 'Troubleshooting' },
        factory:edit_field {
          value = tostring(ok == false and sections or problem or 'no result'),
          width_in_chars = 60,
          height_in_lines = 6,
        },
      },
    }
  end,
}
