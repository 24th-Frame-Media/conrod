-- Packages.lua -- the files Conrod leaves in out\: results and presets.
--
-- A results file is version 1, direction "to-lightroom". A preset file is
-- version 2 with kind "preset". Which file belongs to which folder is worked
-- out here from the album root and the photo paths, so nobody has to choose.

local use = ...
local LrPathUtils = import 'LrPathUtils'
local Json = use 'Json'
local Paths = use 'Paths'
local Util = use 'Util'

local Packages = {}

local FORMAT = 'conrod.lightroom.bridge'
local MAX_VERSION = 2

local function plainKind(data)
  local kind = data.kind
  if kind == Json.null then
    kind = nil
  end
  return kind
end

-- Reads one file of Conrod's. Never raises: a file that cannot be used is
-- returned with its cause in info.error.
function Packages.parse(path)
  local info = { path = path, name = LrPathUtils.leafName(path) }
  local text, readProblem = Paths.readText(path)
  if not text then
    info.error = readProblem or 'the file could not be read'
    info.created = Paths.modifiedUnix(path) or 0
    return info
  end
  local data, decodeProblem = Json.decode(text)
  if type(data) ~= 'table' then
    info.error = decodeProblem or 'the file is not a JSON object'
    info.created = Paths.modifiedUnix(path) or 0
    return info
  end
  info.data = data
  info.created = Paths.isoToUnix(data.created_at) or Paths.modifiedUnix(path) or 0
  if type(data.album) == 'table' then
    if type(data.album.label) == 'string' then
      info.label = data.album.label
    end
    if type(data.album.root) == 'string' and data.album.root ~= '' then
      info.root = data.album.root
      -- The root and its other spellings (the drive letters of its share).
      info.roots = { data.album.root }
      if type(data.album.aliases) == 'table' then
        for _, alias in ipairs(data.album.aliases) do
          if type(alias) == 'string' and alias ~= '' then
            info.roots[#info.roots + 1] = alias
          end
        end
      end
    end
    if type(data.album.job_id) == 'number' then
      info.albumId = data.album.job_id
    end
  end
  if type(data.photos) == 'table' then
    info.count = #data.photos
  end
  local kind = plainKind(data)
  if type(kind) == 'string' then
    info.kind = kind
  end
  info.isPreset = kind == 'preset'
  if info.isPreset and type(data.preset) == 'table' and data.preset ~= Json.null
    and type(data.preset.name) == 'string' then
    info.presetName = data.preset.name
  end
  if type(data.version) == 'number' then
    info.version = data.version
  end
  info.tooNew = data.format == FORMAT and info.version ~= nil and info.version > MAX_VERSION
    and data.direction == 'to-lightroom'
  return info
end

-- Returns true plus the kind ('results' or 'preset') on success, or nil plus
-- the technical reason. Version 1 is a results file; version 2 must carry
-- kind "preset". Anything else, and any higher version, is refused so a file
-- can never reach the wrong path: results never apply a preset, and a preset
-- never writes stars, flags, colours, keywords or collections.
function Packages.validate(data)
  if type(data) ~= 'table' then
    return nil, 'the file is not a JSON object'
  end
  if data.format ~= FORMAT then
    return nil, string.format('unknown format %q (expected %q)', tostring(data.format), FORMAT)
  end
  local version = data.version
  if type(version) ~= 'number' or version % 1 ~= 0 then
    return nil, string.format('version %s is missing or not an integer', tostring(version))
  end
  if version > MAX_VERSION then
    return nil, string.format('version %d is newer than this plug-in supports (%d)',
      version, MAX_VERSION)
  end
  if version < 1 then
    return nil, string.format('version %d is not supported', version)
  end
  if data.direction ~= 'to-lightroom' then
    return nil, string.format('direction is %q, expected "to-lightroom"',
      tostring(data.direction))
  end
  if type(data.photos) ~= 'table' then
    return nil, 'photos is missing or not an array'
  end
  local kind = plainKind(data)
  if version == 1 then
    if kind == nil or kind == 'verdicts' then
      return true, 'results'
    end
    if kind == 'preset' then
      return nil, 'kind "preset" needs version 2, this file is version 1'
    end
    return nil, string.format('unknown kind %q for a version 1 file', tostring(kind))
  end
  if kind == 'preset' then
    return true, 'preset'
  end
  if kind == nil then
    return nil, 'version 2 files must have kind "preset", this one has no kind'
  end
  return nil, string.format('version 2 files must have kind "preset", got %q', tostring(kind))
end

-- Lists out\ newest first. cache (optional) keeps what was read, so a file is
-- parsed again only when it changed.
function Packages.list(folders, cache)
  local found = {}
  local seen = {}
  for _, path in ipairs(Paths.list(folders['out'])) do
    if LrPathUtils.leafName(path):lower():match('%.json$') then
      local stamp = Paths.modifiedUnix(path)
      local entry = cache and cache[path]
      if not entry or entry.stamp ~= stamp then
        entry = { stamp = stamp, info = Packages.parse(path) }
        if cache then
          cache[path] = entry
        end
      end
      seen[path] = true
      found[#found + 1] = entry.info
    end
  end
  if cache then
    for path in pairs(cache) do
      if type(cache[path]) == 'table' and cache[path].info and not seen[path] then
        cache[path] = nil
      end
    end
  end
  table.sort(found, function(a, b)
    if a.created ~= b.created then
      return a.created > b.created
    end
    return a.name > b.name
  end)
  return found
end

-- What kind a parsed file is: 'results', 'preset', 'tooNew', or nil for a
-- file that cannot be used.
function Packages.kindOf(info)
  if not info.data then
    return nil
  end
  if info.tooNew then
    return 'tooNew'
  end
  local ok, kind = Packages.validate(info.data)
  if ok then
    return kind
  end
  return nil
end

-- Does this file belong to the folder in view? By the album root when it has
-- one (the folder may be the root, below it, or above it), otherwise by where
-- its photos are.
function Packages.matchesFolder(info, folder)
  if not info.data or not folder then
    return false
  end
  if info.root then
    for _, root in ipairs(info.roots) do
      if Util.isInside(folder, root) or Util.isInside(root, folder) then
        return true
      end
    end
    return false
  end
  for index, entry in ipairs(info.data.photos or {}) do
    if index > 200 then
      break
    end
    if type(entry) == 'table' and Util.isInside(entry.path, folder) then
      return true
    end
  end
  return false
end

-- Is this file the one of this album (an entry of status\albums.json)? By the
-- album's number when both have one, else by its root, else by where its
-- photos are.
function Packages.belongsToAlbum(info, album)
  if not info.data or not album then
    return false
  end
  if info.albumId ~= nil and type(album.id) == 'number' then
    return info.albumId == album.id
  end
  if info.root then
    for _, root in ipairs(info.roots) do
      if Util.matchRoot(root, album.roots or { album.root }) == 'same' then
        return true
      end
    end
    return false
  end
  for index, entry in ipairs(info.data.photos or {}) do
    if index > 200 then
      break
    end
    if type(entry) == 'table' and Util.isInside(entry.path, album.root) then
      return true
    end
  end
  return false
end

-- Does this file hold photos from any of these folders (Catalog.footprint)?
-- Used when there is no album to go by.
function Packages.coversFolders(info, footprint)
  if not info.data or not footprint or #footprint.folders == 0 then
    return false
  end
  if info.root then
    for _, folder in ipairs(footprint.folders) do
      if Util.matchRoot(folder.path, info.roots) then
        return true
      end
    end
    return false
  end
  local known = {}
  for _, folder in ipairs(footprint.folders) do
    known[folder.key] = true
  end
  for index, entry in ipairs(info.data.photos or {}) do
    if index > 200 then
      break
    end
    if type(entry) == 'table' and type(entry.path) == 'string' then
      local parent = Util.parentOf(entry.path)
      if parent and known[Util.pathKey(parent)] then
        return true
      end
    end
  end
  return false
end

-- The newest file of this kind that matches. Only the newest is used; older
-- ones are never listed.
function Packages.newest(list, kind, matches)
  for _, info in ipairs(list) do
    local fileKind = Packages.kindOf(info)
    if (fileKind == kind or fileKind == 'tooNew') and matches(info) then
      return info, fileKind
    end
  end
  return nil
end

-- How many picks a results file carries, for "96 keepers are ready".
function Packages.keepers(info)
  if not info.data or type(info.data.photos) ~= 'table' then
    return nil
  end
  local number = 0
  for _, entry in ipairs(info.data.photos) do
    if type(entry) == 'table' and entry.pick == 1 then
      number = number + 1
    end
  end
  return number
end

return Packages
