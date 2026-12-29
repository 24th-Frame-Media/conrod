-- Catalog.lua -- reading Lightroom: what is in view, what is selected, and the
-- stars, flags and colours of many photos.
--
-- Reading never changes anything. A folder of 5,000 photos is read in slices
-- with one batch call each and a yield between slices, so Lightroom stays
-- usable while it is read.

local use = ...
local LrApplication = import 'LrApplication'
local LrTasks = import 'LrTasks'
local Util = use 'Util'

local Catalog = {}

Catalog.SLICE = 500

local safe = Util.pcall

local COLOURS = { red = true, yellow = true, green = true, blue = true, purple = true }
Catalog.COLOURS = COLOURS

function Catalog.active()
  return LrApplication.activeCatalog()
end

--- What is in view ------------------------------------------------------------------------------

local function call(object, name, ...)
  if type(object) ~= 'table' or type(object[name]) ~= 'function' then
    return nil
  end
  local args = { ... }
  local ok, value = safe(function() return object[name](object, unpack(args)) end)
  if ok then
    return value
  end
  return nil
end

-- { kind = 'folder' | 'collection' | 'library' | 'several' | 'other' | 'none',
--   name, path, source }
function Catalog.view(catalog)
  local ok, sources = safe(function() return catalog:getActiveSources() end)
  if not ok or type(sources) ~= 'table' or #sources == 0 then
    return { kind = 'none' }
  end
  if #sources > 1 then
    return { kind = 'several' }
  end
  local source = sources[1]
  if type(source) == 'string' then
    if source == 'entire_library' or source == catalog.kAllPhotos then
      return { kind = 'library' }
    end
    return { kind = 'other' }
  end
  if type(source) ~= 'table' then
    return { kind = 'none' }
  end
  local path = call(source, 'getPath')
  if type(path) == 'string' and path ~= '' and type(source.getPhotos) == 'function' then
    local name = call(source, 'getName')
    if type(name) ~= 'string' or name == '' then
      name = Util.leafName(path)
    end
    return { kind = 'folder', name = name, path = path, source = source }
  end
  if type(source.getPhotos) == 'function' and type(source.getName) == 'function' then
    local name = call(source, 'getName')
    local smart = call(source, 'isSmartCollection')
    local okId, id = safe(function() return source.localIdentifier end)
    return { kind = 'collection', name = type(name) == 'string' and name or '',
      smart = smart == true, source = source, id = okId and type(id) == 'number' and id or nil }
  end
  return { kind = 'other' }
end

-- How many photos are selected. With nothing selected Lightroom's
-- getTargetPhotos() returns the whole filmstrip, so the selection is counted
-- only when there is an active photo.
function Catalog.selection(catalog)
  local target = nil
  local ok, value = safe(function() return catalog:getTargetPhoto() end)
  if ok then
    target = value
  end
  if target == nil then
    return { count = 0 }
  end
  local okPhotos, photos = safe(function() return catalog:getTargetPhotos() end)
  if not okPhotos or type(photos) ~= 'table' then
    return { count = 1, target = target, photos = { target } }
  end
  return { count = #photos, target = target, photos = photos }
end

-- Photos of the folder or collection in view.
function Catalog.viewPhotos(view, includeSub)
  local ok, photos
  if view.kind == 'folder' then
    ok, photos = safe(function() return view.source:getPhotos(includeSub and true or false) end)
  elseif view.kind == 'collection' then
    ok, photos = safe(function() return view.source:getPhotos() end)
  else
    return nil, 'nothing to read'
  end
  if not ok or type(photos) ~= 'table' then
    return nil, tostring(photos or 'Lightroom returned no photos')
  end
  return photos
end

--- Marks -------------------------------------------------------------------------------------------

function Catalog.rating(raw)
  local value = tonumber(raw)
  if value == nil then
    return nil
  end
  value = math.floor(value + 0.5)
  if value < 0 then
    return 0
  elseif value > 5 then
    return 5
  end
  return value
end

function Catalog.pick(raw)
  local value = tonumber(raw)
  if value == nil then
    return nil
  end
  if value < 0 then
    return -1
  elseif value > 0 then
    return 1
  end
  return 0
end

-- A photo with no colour reports 'gray'. A colour name Conrod knows is
-- returned as it is; anything else (no colour, a custom label that reads
-- 'white') is nil.
function Catalog.colour(raw)
  if type(raw) ~= 'string' then
    return nil
  end
  local name = raw:lower()
  if COLOURS[name] then
    return name
  end
  return nil
end

-- True when the photo has a colour or a custom label.
function Catalog.hasColour(raw)
  if type(raw) ~= 'string' then
    return false
  end
  local name = raw:lower()
  return not (name == '' or name == 'none' or name == 'gray' or name == 'grey')
end

--- Reading many photos --------------------------------------------------------------------------------

local KEYS = { 'path', 'isVirtualCopy', 'isVideo', 'rating', 'pickStatus', 'colorNameForLabel' }

local function rowOf(photo, values)
  local path = values.path
  if type(path) ~= 'string' or path == '' then
    path = nil
  end
  return {
    photo = photo,
    path = path,
    rating = Catalog.rating(values.rating),
    pick = Catalog.pick(values.pickStatus),
    colourRaw = values.colorNameForLabel,
    label = Catalog.colour(values.colorNameForLabel),
    copy = values.isVirtualCopy and true or false,
    video = values.isVideo and true or false,
  }
end

-- Reads these photos in slices. progress is optional; when it is cancelled
-- this returns nil, 'cancelled'. Returns the rows in the order of the photos.
function Catalog.read(catalog, photos, progress)
  local rows = {}
  local total = #photos
  local index = 1
  while index <= total do
    if progress and progress:isCanceled() then
      return nil, 'cancelled'
    end
    local last = math.min(index + Catalog.SLICE - 1, total)
    local slice = {}
    for position = index, last do
      slice[#slice + 1] = photos[position]
    end
    local ok, batch = safe(function() return catalog:batchGetRawMetadata(slice, KEYS) end)
    for _, photo in ipairs(slice) do
      local values = ok and type(batch) == 'table' and batch[photo] or nil
      if type(values) ~= 'table' then
        values = {}
        for _, key in ipairs(KEYS) do
          local okOne, value = safe(function() return photo:getRawMetadata(key) end)
          if okOne then
            values[key] = value
          end
        end
      end
      rows[#rows + 1] = rowOf(photo, values)
    end
    if progress then
      progress:setPortionComplete(last, total)
    end
    index = last + 1
    LrTasks.yield()
  end
  return rows
end

-- Where the photos are, without anything else: each file once (a virtual
-- copy shares its master's path), counted per folder. missing is how many
-- photos have no usable path (offline, or Lightroom would not say).
-- { photos, total, missing, folders = { { path, key, count } } }
local function footprintOf(paths, count)
  local footprint = { photos = count, total = 0, missing = 0, folders = {} }
  local seen, byKey = {}, {}
  for index = 1, count do
    local path = paths[index]
    local parent = type(path) == 'string' and Util.parentOf(path) or nil
    if not parent then
      footprint.missing = footprint.missing + 1
    else
      local fileKey = Util.pathKey(path)
      if not seen[fileKey] then
        seen[fileKey] = true
        footprint.total = footprint.total + 1
        local key = Util.pathKey(parent)
        local folder = byKey[key]
        if not folder then
          folder = { path = parent, key = key, count = 0 }
          byKey[key] = folder
          footprint.folders[#footprint.folders + 1] = folder
        end
        folder.count = folder.count + 1
      end
    end
  end
  table.sort(footprint.folders, function(a, b) return a.key < b.key end)
  return footprint
end

function Catalog.footprintOfRows(rows)
  local paths = {}
  for index, row in ipairs(rows) do
    paths[index] = row.path or false
  end
  return footprintOf(paths, #rows)
end

-- Reads the paths of these photos in one batch call. When Lightroom will not
-- say, every photo counts as one without a path (unreadable = true).
function Catalog.footprint(catalog, photos)
  local count = #photos
  if count == 0 then
    return footprintOf({}, 0)
  end
  local ok, batch = safe(function() return catalog:batchGetRawMetadata(photos, { 'path' }) end)
  if not ok or type(batch) ~= 'table' then
    local footprint = footprintOf({}, count)
    footprint.unreadable = true
    return footprint
  end
  local paths = {}
  for index, photo in ipairs(photos) do
    local values = batch[photo]
    paths[index] = type(values) == 'table' and values.path or false
  end
  return footprintOf(paths, count)
end

-- The masters by path. A virtual copy shares its master's path, and what is
-- written to the master is what the photographer sees.
function Catalog.byPath(rows)
  local map = {}
  for _, row in ipairs(rows) do
    if row.path and not row.copy then
      local key = Util.pathKey(row.path)
      if map[key] == nil then
        map[key] = row
      end
    end
  end
  return map
end

-- One row per file, masters first, sorted by path, so a request reads the same
-- every time.
function Catalog.uniqueFiles(rows)
  local byKey, order = {}, {}
  for _, row in ipairs(rows) do
    if row.path then
      local key = Util.pathKey(row.path)
      local existing = byKey[key]
      if not existing then
        byKey[key] = row
        order[#order + 1] = key
      elseif existing.copy and not row.copy then
        byKey[key] = row
      end
    end
  end
  table.sort(order)
  local files = {}
  for _, key in ipairs(order) do
    files[#files + 1] = byKey[key]
  end
  return files
end

-- Has any mark that Conrod would want to know about.
function Catalog.hasMarks(row)
  return (row.rating or 0) > 0 or (row.pick or 0) ~= 0 or row.label ~= nil
end

-- The smallest set of folders that hold these files: each folder once.
function Catalog.foldersOf(files)
  local seen, folders = {}, {}
  for _, row in ipairs(files) do
    local parent = Util.parentOf(row.path)
    if parent then
      local key = Util.pathKey(parent)
      if not seen[key] then
        seen[key] = true
        folders[#folders + 1] = parent
      end
    end
  end
  table.sort(folders, function(a, b) return Util.pathKey(a) < Util.pathKey(b) end)
  return folders
end

return Catalog
