-- Prefs.lua -- what the plug-in remembers between uses, in LrPrefs.
--
-- Menu scripts are loaded again on every use, so nothing is kept in module
-- state. The "replace" choice is not here on purpose: it is off every time.

local use = ...
local Util = use 'Util'

local Prefs = {}

local DEFAULTS = {
  stars = true,
  flags = true,
  colours = true,
  keywords = true,
  collection = true,
  carCollections = true,
  includeSub = true,
  rejectNoteSeen = false,
  conrodExe = '',
}

local memory = {}

local function store()
  local ok, LrPrefs = Util.pcall(import, 'LrPrefs')
  if ok and type(LrPrefs) == 'table' and type(LrPrefs.prefsForPlugin) == 'function' then
    local okPrefs, prefs = Util.pcall(function() return LrPrefs.prefsForPlugin() end)
    if okPrefs and type(prefs) == 'table' then
      return prefs
    end
  end
  return memory
end

function Prefs.get(key)
  local value = store()[key]
  if value == nil then
    return DEFAULTS[key]
  end
  return value
end

function Prefs.set(key, value)
  store()[key] = value
end

-- The choices about what to bring in from Conrod, plus replace (always off).
function Prefs.bringIn()
  return {
    stars = Prefs.get('stars') ~= false,
    flags = Prefs.get('flags') ~= false,
    colours = Prefs.get('colours') ~= false,
    keywords = Prefs.get('keywords') ~= false,
    collection = Prefs.get('collection') ~= false,
    carCollections = Prefs.get('carCollections') ~= false,
    replace = false,
    rejectNoteSeen = Prefs.get('rejectNoteSeen') == true,
  }
end

return Prefs
