-- Presets.lua -- giving photos a develop preset Lightroom already has.
--
-- Develop settings change only here, only by applying a preset object that
-- Lightroom itself returns, and only to the photos Conrod listed. Photos that
-- already have edits are skipped unless Conrod said to include them. The
-- preset is found by exact name and optional group: Lightroom's own preset ids are not
-- the ids inside the preset files, so they are never used.

local use = ...
local LrApplication = import 'LrApplication'
local Catalog = use 'Catalog'
local Json = use 'Json'
local Util = use 'Util'
local Write = use 'Write'

local Presets = {}

local safe = Util.pcall

-- Can this Lightroom list presets at all?
function Presets.supported()
  return type(LrApplication.developPresetFolders) == 'function'
end

-- Can this photo take a preset? Older versions of the SDK have no such call.
function Presets.canApplyTo(photo)
  return type(photo) == 'table' and type(photo.applyDevelopPreset) == 'function'
end

-- Reads the preset block of a preset file. Returns { name, group, includeEdited }
-- or nil plus the technical reason. The id in the file is ignored.
function Presets.fromPackage(data)
  local preset = data.preset
  if type(preset) ~= 'table' or preset == Json.null then
    return nil, 'preset is missing or not an object'
  end
  if type(preset.name) ~= 'string' or Util.trim(preset.name) == '' then
    return nil, 'preset.name is missing or not a string'
  end
  local group = preset.group
  if group == nil or group == Json.null or group == '' then
    group = nil
  elseif type(group) ~= 'string' then
    return nil, 'preset.group is not a string or null'
  end
  return {
    name = preset.name,
    group = group,
    includeEdited = data.include_edited == true,
  }
end

-- With no group, prefer an exact match in User Presets. If none, try all
-- folders: the SDK does not promise an English name. Returns the preset, or nil plus
-- 'notfound' or 'ambiguous', or plus 'unreadable' and a cause when a
-- folder's presets cannot be read: a folder that fails is never quietly
-- skipped, or a preset could look unique, or missing, when it is neither.
function Presets.find(info)
  if not Presets.supported() then
    return nil, 'unreadable', 'Lightroom has no list of presets'
  end
  local okFolders, folders = safe(function() return LrApplication.developPresetFolders() end)
  if not okFolders then
    return nil, 'unreadable', tostring(folders)
  end
  if type(folders) ~= 'table' then
    return nil, 'unreadable', 'Lightroom returned no preset folder list'
  end
  local candidates, preferred, seen = {}, {}, {}
  local unreadable = nil
  local function visit(folder, depth)
    if folder == nil or seen[folder] or unreadable then
      return
    end
    seen[folder] = true
    local folderName = nil
    local okName, name = safe(function() return folder:getName() end)
    if okName and type(name) == 'string' then
      folderName = name
    end
    local okPresets, presets = safe(function() return folder:getDevelopPresets() end)
    if not okPresets then
      unreadable = string.format('folder %s: %s', folderName or '(unnamed folder)', tostring(presets))
      return
    end
    if type(presets) ~= 'table' then
      unreadable = string.format('folder %s returned no preset list', folderName or '(unnamed folder)')
      return
    end
    for _, preset in ipairs(presets) do
      local okPresetName, presetName = safe(function() return preset:getName() end)
      if okPresetName and presetName == info.name and (not info.group or folderName == info.group) then
        if not info.group and folderName == 'User Presets' then
          preferred[#preferred + 1] = preset
        else
          candidates[#candidates + 1] = preset
        end
      end
    end
    -- The documented folder API lists direct presets only. If a build also
    -- exposes child folders, walk them too; this is guarded and optional.
    if depth < 8 and type(folder.getChildFolders) == 'function' then
      local okChildren, children = safe(function() return folder:getChildFolders() end)
      if okChildren and type(children) == 'table' then
        for _, child in ipairs(children) do
          visit(child, depth + 1)
        end
      end
    end
  end
  for _, folder in ipairs(folders) do
    visit(folder, 0)
  end
  if unreadable then
    return nil, 'unreadable', unreadable
  end
  if #preferred > 0 then
    candidates = preferred
  end
  if #candidates == 1 then
    return candidates[1]
  end
  if #candidates > 1 then
    return nil, 'ambiguous'
  end
  return nil, 'notfound'
end

-- The photos that already have adjustments, found with a catalog search:
--   catalog:findPhotos { searchDesc = { criteria = "hasAdjustments",
--     operation = "isTrue", value = true } }
-- Returns { byPhoto, byPath } or nil plus a reason when the search fails or
-- errors; the caller must then stop and change nothing rather than assume
-- photos are unedited.
function Presets.edited(catalog)
  local ok, found = safe(function()
    return catalog:findPhotos({
      searchDesc = { criteria = 'hasAdjustments', operation = 'isTrue', value = true },
    })
  end)
  if not ok then
    return nil, tostring(found)
  end
  if type(found) ~= 'table' then
    return nil, 'the search returned no photo list'
  end
  -- Keyed by photo object, and also by master path: the same photo may come
  -- back from different calls as a different object.
  local byPhoto, byPath = {}, {}
  for _, photo in ipairs(found) do
    byPhoto[photo] = true
  end
  if #found > 0 then
    local rows = Catalog.read(catalog, found)
    for _, row in ipairs(rows or {}) do
      if row.path and not row.copy then
        byPath[Util.pathKey(row.path)] = true
      end
    end
  end
  return { byPhoto = byPhoto, byPath = byPath }
end

-- Sorts the photos of a preset file: toApply, edited (skipped), others (not
-- in this folder), skipped (videos, entries with no path).
function Presets.plan(info, byPath, edited, includeEdited)
  local plan = { toApply = {}, edited = {}, others = {}, skipped = {} }
  for _, entry in ipairs(info.data.photos) do
    if type(entry) ~= 'table' or entry == Json.null
      or type(entry.path) ~= 'string' or entry.path == '' then
      plan.skipped[#plan.skipped + 1] = { path = nil, reason = 'entry has no path' }
    else
      local row, key = Util.lookup(byPath, entry.path, info.roots)
      if not row then
        plan.others[#plan.others + 1] = { path = entry.path }
      elseif row.video then
        plan.skipped[#plan.skipped + 1] = { path = entry.path, reason = 'video' }
      elseif not includeEdited and edited and (edited.byPhoto[row.photo] or edited.byPath[key]) then
        plan.edited[#plan.edited + 1] = { path = entry.path, photo = row.photo }
      else
        plan.toApply[#plan.toApply + 1] = { path = entry.path, photo = row.photo }
      end
    end
  end
  return plan
end

-- Applies the preset. Returns Write.run's result.
function Presets.apply(catalog, plan, preset, presetName, progress)
  local function block(items)
    return Write.block(catalog, 'Apply Conrod preset: ' .. presetName, function()
      for _, item in ipairs(items) do
        if not Presets.canApplyTo(item.photo) then
          error('this version of Lightroom cannot apply a preset to a photo', 0)
        end
        item.photo:applyDevelopPreset(preset, nil)
      end
    end)
  end
  return Write.run(plan.toApply, block, progress)
end

return Presets
