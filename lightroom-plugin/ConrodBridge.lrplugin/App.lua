-- App.lua -- finding Conrod, starting it, and reading what it says about its albums.
--
-- Conrod writes app.json at every start (where it is, which version, which
-- bridge version) and status\albums.json whenever something changes. Both
-- are only read here. Nothing is guessed: a missing, old or unreadable file
-- is reported as that.

local use = ...
local LrPathUtils = import 'LrPathUtils'
local LrTasks = import 'LrTasks'
local Json = use 'Json'
local Paths = use 'Paths'
local Prefs = use 'Prefs'
local Util = use 'Util'

local App = {}

-- The first bridge version that understands import, open and results requests.
App.MIN_BRIDGE_VERSION = 2
-- A status file older than this is said to be old, not used.
App.STATUS_MAX_AGE = 86400

local safe = Util.pcall

local function isNull(value)
  return value == nil or value == Json.null
end

local function isWindows(path)
  if rawget(_G, 'WIN_ENV') == true then
    return true
  end
  if rawget(_G, 'MAC_ENV') == true then
    return false
  end
  return type(path) == 'string' and path:match('^%a:[/\\]') ~= nil
end

-- Only a real file named conrod, conrod.exe or Conrod.app counts as Conrod.
function App.validExe(path)
  if type(path) ~= 'string' or path == '' then
    return false
  end
  local leaf = LrPathUtils.leafName(path):lower()
  if leaf ~= 'conrod' and leaf ~= 'conrod.exe' and leaf ~= 'conrod.app' then
    return false
  end
  local kind = Paths.kind(path)
  if leaf == 'conrod.app' then
    return kind == 'directory' or kind == 'file'
  end
  return kind == 'file'
end

-- What is known about Conrod. found is true only when an existing, valid
-- program was named, by app.json or by the choice made in the Plug-in Manager.
function App.info()
  local info = { found = false, bridgeVersion = nil }
  local folders = Paths.folders()
  if folders then
    local text = Paths.readText(folders.appFile)
    if text then
      local data = Json.decode(text)
      if type(data) == 'table' and data.format == 'conrod.app' then
        info.appFile = true
        if type(data.exe) == 'string' then
          info.exe = data.exe
        end
        if type(data.app_version) == 'string' then
          info.appVersion = data.app_version
        end
        if type(data.bridge_version) == 'number' then
          info.bridgeVersion = data.bridge_version
        end
      else
        info.unreadable = true
      end
    end
  end
  if info.exe and App.validExe(info.exe) then
    info.found = true
    return info
  end
  local chosen = Prefs.get('conrodExe')
  if type(chosen) == 'string' and chosen ~= '' and App.validExe(chosen) then
    info.exe = chosen
    info.found = true
    info.chosenByHand = true
  end
  return info
end

-- True when Conrod understands the requests of version 2 and later.
function App.canRequest(info)
  return info.found and type(info.bridgeVersion) == 'number'
    and info.bridgeVersion >= App.MIN_BRIDGE_VERSION
end

-- The program Conrod runs with no arguments: it starts, or a second start
-- only brings the first window to the front. Returns the command line, or
-- nil plus a reason. The path is quoted so spaces, & and non-ASCII letters
-- survive; a path that cannot be quoted safely is refused.
function App.command(exe)
  if not App.validExe(exe) then
    return nil, 'not a Conrod program'
  end
  if exe:find('["%%\r\n]') then
    return nil, 'the path has a character that cannot be quoted'
  end
  if isWindows(exe) then
    -- cmd /c strips the outer pair of quotes; start returns at once, so the
    -- task does not wait for Conrod to close.
    return string.format('"start "" "%s""', exe)
  end
  return string.format("open '%s'", (exe:gsub("'", "'\\''")))
end

-- Starts or focuses Conrod. Returns true, or false plus the technical cause.
function App.launch(info)
  info = info or App.info()
  if not info.found then
    return false, 'Conrod was not found'
  end
  local command, problem = App.command(info.exe)
  if not command then
    return false, problem
  end
  local ok, code = safe(function() return LrTasks.execute(command) end)
  if not ok then
    return false, tostring(code)
  end
  if code ~= 0 and code ~= nil then
    return false, string.format('%s returned %s', command, tostring(code))
  end
  return true
end

--- status\albums.json ------------------------------------------------------------------------

-- Returns { kind = 'missing' | 'unreadable' | 'old' | 'ok', albums = {...},
-- age = seconds, cause = text }. 'old' still carries the albums, but nothing
-- may be said from them.
function App.status()
  local folders = Paths.folders()
  if not folders or not Paths.isFile(folders.statusFile) then
    return { kind = 'missing', albums = {} }
  end
  local text, readProblem = Paths.readText(folders.statusFile)
  if not text then
    return { kind = 'unreadable', albums = {}, cause = readProblem }
  end
  local data, decodeProblem = Json.decode(text)
  if type(data) ~= 'table' or data.format ~= 'conrod.lightroom.status'
    or type(data.albums) ~= 'table' then
    return { kind = 'unreadable', albums = {},
      cause = decodeProblem or 'the file is not a Conrod status file' }
  end
  local writtenAt = Paths.isoToUnix(data.written_at) or Paths.modifiedUnix(folders.statusFile)
  if not writtenAt then
    return { kind = 'unreadable', albums = {}, cause = 'the file has no time' }
  end
  local albums = {}
  for _, album in ipairs(data.albums) do
    if type(album) == 'table' and type(album.root) == 'string' then
      -- The other spellings of the folder (the drive letters of its share).
      local roots = { album.root }
      if type(album.aliases) == 'table' then
        for _, alias in ipairs(album.aliases) do
          if type(alias) == 'string' and alias ~= '' then
            roots[#roots + 1] = alias
          end
        end
      end
      albums[#albums + 1] = {
        id = album.id,
        label = type(album.label) == 'string' and album.label or nil,
        root = album.root,
        roots = roots,
        state = type(album.state) == 'string' and album.state or nil,
        photos = type(album.photos) == 'number' and album.photos or 0,
        done = type(album.done) == 'number' and album.done or 0,
        resultsAt = (not isNull(album.results_at)) and Paths.isoToUnix(album.results_at) or nil,
      }
    end
  end
  local age = os.time() - writtenAt
  return {
    kind = age > App.STATUS_MAX_AGE and 'old' or 'ok',
    albums = albums,
    age = age,
  }
end

-- The album that holds the folder in view: one with that very root first,
-- then the closest one above it. A folder below an album's root is part of
-- that album. Nothing else is guessed.
function App.albumForFolder(status, folderPath)
  if not folderPath then
    return nil
  end
  local best, bestLength
  for _, album in ipairs(status.albums) do
    local kind, length = Util.matchRoot(folderPath, album.roots or { album.root })
    if kind == 'same' then
      return album
    end
    if kind and (not best or length > bestLength) then
      best, bestLength = album, length
    end
  end
  return best
end

-- A collection has no folder, so its album is found by where its photos
-- are (footprint: see Catalog.footprint). Every folder goes to the album that
-- holds it; the album with most of the photos wins. Only among albums that
-- hold equally many does the name of the collection decide, and then the
-- first one in the list. An album that holds none of the photos is never
-- taken. The name alone is the last resort when no photo has a path.
function App.albumForCollection(status, footprint, name)
  if not footprint or footprint.total == 0 then
    if footprint and footprint.missing > 0 then
      return App.albumForLabel(status, name)
    end
    return nil
  end
  local score = {}
  for _, folder in ipairs(footprint.folders) do
    local album = App.albumForFolder(status, folder.path)
    if album then
      score[album] = (score[album] or 0) + folder.count
    end
  end
  local best, top = nil, 0
  for _, album in ipairs(status.albums) do
    local held = score[album] or 0
    if held > top then
      best, top = album, held
    elseif held == top and held > 0 and album.label == name and best.label ~= name then
      best = album
    end
  end
  return best
end

-- How many photos of the footprint this album does not hold: those in other
-- folders, and those whose path could not be read.
function App.notInAlbum(status, footprint, album)
  local held = 0
  for _, folder in ipairs(footprint.folders) do
    if Util.matchRoot(folder.path, album.roots or { album.root }) then
      held = held + folder.count
    end
  end
  return footprint.total - held + footprint.missing
end

-- Albums are sorted newest first among equals: the newest album wins.
local function newerFirst(a, b)
  return (a.id or 0) > (b.id or 0)
end

-- Every album that can hold photos of the view, closest first. Two albums can
-- have the same root (a second card copied into the folder), and an event
-- folder can hold albums of its subfolders, so one album is never enough.
--   folder view: an album whose root is the folder, or above it (it holds the
--     folder), then those whose root is below it. Same root first, then the
--     closest one above, then the ones below, newest first.
--   collection view: an album whose root is, or is above, the folder of at
--     least one photo; most photos held first. An album that holds none of the
--     photos is never in the list.
-- Returns albums, in that order.
function App.albumsOfView(status, view, footprint)
  local found = {}
  if view.kind == 'folder' and view.path then
    for _, album in ipairs(status.albums) do
      local roots = album.roots or { album.root }
      local kind, length = Util.matchRoot(view.path, roots)
      if kind == 'same' then
        found[#found + 1] = { album = album, rank = 1, length = length }
      elseif kind then
        found[#found + 1] = { album = album, rank = 2, length = length }
      else
        for _, root in ipairs(roots) do
          if Util.isInside(root, view.path) then
            found[#found + 1] = { album = album, rank = 3, length = 0 }
            break
          end
        end
      end
    end
    table.sort(found, function(a, b)
      if a.rank ~= b.rank then
        return a.rank < b.rank
      end
      if a.length ~= b.length then
        return a.length > b.length
      end
      return newerFirst(a.album, b.album)
    end)
  elseif view.kind == 'collection' and footprint then
    if footprint.total == 0 then
      local album = footprint.missing > 0 and App.albumForLabel(status, view.name) or nil
      return album and { album } or {}
    end
    for _, album in ipairs(status.albums) do
      local held = 0
      for _, folder in ipairs(footprint.folders) do
        if Util.matchRoot(folder.path, album.roots or { album.root }) then
          held = held + folder.count
        end
      end
      if held > 0 then
        found[#found + 1] = { album = album, held = held }
      end
    end
    table.sort(found, function(a, b)
      if a.held ~= b.held then
        return a.held > b.held
      end
      return newerFirst(a.album, b.album)
    end)
  end
  local albums = {}
  for index, entry in ipairs(found) do
    albums[index] = entry.album
  end
  return albums
end

-- The album the window talks about when several match: the one that carries
-- the collection's name, else the newest one that is being scanned (the one
-- that needs attention), else the closest.
function App.primaryAlbum(albums, view)
  if view.kind == 'collection' and view.name then
    for _, album in ipairs(albums) do
      if album.label == view.name then
        return album
      end
    end
  end
  local scanning
  for _, album in ipairs(albums) do
    if album.state == 'scanning' and (not scanning or newerFirst(album, scanning)) then
      scanning = album
    end
  end
  return scanning or albums[1]
end

-- An album with exactly this name. Only the last resort for a collection.
function App.albumForLabel(status, label)
  if not label then
    return nil
  end
  for _, album in ipairs(status.albums) do
    if album.label == label then
      return album
    end
  end
  return nil
end

return App
