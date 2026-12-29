-- run-json-selftest.lua -- runs the Json.lua tests outside Lightroom.
--
--   nix shell nixpkgs#lua5_1 -c lua scripts/run-json-selftest.lua
--
-- Prints one line per test and exits non-zero on failure. The plug-in's own
-- Selftest.lua cannot do this itself: it must load in Lightroom, which has
-- no print and no os.exit.
local scriptPath = 'scripts/run-json-selftest.lua'
if type(arg) == 'table' and type(arg[0]) == 'string' and arg[0] ~= '' then
  scriptPath = arg[0]
end
local scriptDirectory = scriptPath:match('^(.*)[/\\][^/\\]+$') or '.'
local pluginDir = scriptDirectory .. '/../lightroom-plugin/ConrodBridge.lrplugin'
_G._PLUGIN = { path = pluginDir }
local Selftest = dofile(pluginDir .. '/Selftest.lua')
local lines, failures = Selftest.run()
for _, line in ipairs(lines) do
  print(line)
end
os.exit(failures > 0 and 1 or 0)
