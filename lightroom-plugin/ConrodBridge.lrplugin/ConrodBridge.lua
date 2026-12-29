-- ConrodBridge.lua -- implementation of the Conrod Bridge plug-in.
--
-- Two-way, file-based bridge with the conrod photo-culling app. The envelope
-- and the folder contract are defined in docs/plans/lightroom-bridge.md:
--
--   %USERPROFILE%\.conrod\bridge\in\      flags written for conrod
--   %USERPROFILE%\.conrod\bridge\out\     verdicts written by conrod
--   %USERPROFILE%\.conrod\bridge\done\    packages consumed successfully
--   %USERPROFILE%\.conrod\bridge\failed\  packages that could not be read
--
-- Rules honoured here: never delete or rename a photo, never write a
-- rating/pick/label, keyword or collection the package does not carry, and
-- keep catalog write locks short (50 photos per write block). Develop
-- settings are changed only by a version 2 preset package, only by applying
-- a preset Lightroom already has, and only to the photos that package lists
-- (skipping photos that already have adjustments unless the package says
-- to include them).

local LrApplication = import 'LrApplication'
local LrBinding = import 'LrBinding'
local LrDialogs = import 'LrDialogs'
local LrFileUtils = import 'LrFileUtils'
local LrFunctionContext = import 'LrFunctionContext'
local LrPathUtils = import 'LrPathUtils'
local LrProgressScope = import 'LrProgressScope'
local LrShell = import 'LrShell'
local LrTasks = import 'LrTasks'
local LrView = import 'LrView'

local Json = dofile(LrPathUtils.child(_PLUGIN.path, 'Json.lua'))

local Bridge = {}

local FORMAT = 'conrod.lightroom.bridge'
local FORMAT_VERSION = 1 -- the version this plug-in writes to conrod
local MAX_PACKAGE_VERSION = 2 -- the newest incoming package version accepted
local PLUGIN_VERSION = '1.0.0'
local CHUNK_SIZE = 50
local WRITE_TIMEOUT = 60
local COLLECTION_SET_NAME = 'Conrod'
-- Lightroom dates are seconds since 2001-01-01T00:00:00Z.
local LR_EPOCH_OFFSET = 978307200

local COLORS = {
  red = true,
  yellow = true,
  green = true,
  blue = true,
  purple = true,
}

--- Small helpers -------------------------------------------------------------

local function trim(text)
  return (text:gsub('^%s+', ''):gsub('%s+$', ''))
end

-- Lua's pcall() detaches the call from Lightroom's cooperative tasking, so
-- anything that may yield (dialogs, write blocks, creating keywords and
-- collections) fails inside it ("attempt to yield across metamethod/C-call
-- boundary"). Every protected call in this plug-in goes through
-- LrTasks.pcall(), inside a write block most of all.
local function taskPcall(func, ...)
  if type(LrTasks.pcall) == 'function' then
    return LrTasks.pcall(func, ...)
  end
  return pcall(func, ...)
end

-- Runs one catalog:withWriteAccessDo block. Since SDK 4.0 the call returns
-- "executed", "queued" or "aborted" and does not throw when write access is
-- not obtained within the timeout: an aborted block never ran its function.
-- A nil status is the pre-4.0 result and is accepted only when the body
-- really ran. Returns:
--   'executed'  the block ran to the end and Lightroom kept its changes
--   'busy'      the block never ran; nothing was changed
--   'refused'   the block ran and Lightroom ended it, which undoes the whole
--               block: one value Lightroom refuses ends the batch even when
--               the call sits inside a pcall (Lightroom Classic 16.0.1:
--               setRawMetadata('rating', 0) is "Invalid rating: 0").
-- The second result is the technical cause.
local function runWriteBlock(catalog, name, body)
  local ran = false
  local ok, status = taskPcall(function()
    return catalog:withWriteAccessDo(name, function()
      ran = true
      body()
    end, { timeout = WRITE_TIMEOUT })
  end)
  if not ok then
    if ran then
      return 'refused', tostring(status)
    end
    return 'busy', tostring(status)
  end
  if not ran then
    return 'busy', string.format('the write block did not run (%s)', tostring(status))
  end
  if status ~= nil and status ~= 'executed' then
    return 'busy', string.format('the write block did not run to completion (%s)',
      tostring(status))
  end
  return 'executed'
end

local function busyError(detail)
  error(string.format('Lightroom was busy: write access was not obtained, '
    .. 'so nothing was changed in this chunk (%s)', tostring(detail)), 0)
end

-- Absolute paths from Windows, compared case-insensitively with one
-- separator. Package paths come from conrod on Windows, so '\' is canonical.
local function normalizePath(path)
  if type(path) ~= 'string' then
    return nil
  end
  local normalized = path:gsub('/', '\\')
  normalized = normalized:gsub('%s+$', '')
  return normalized:lower()
end

local function filePart(text)
  local name = tostring(text or ''):gsub('[^%w%-%._ ]', '-')
  name = name:gsub('%s+', '-')
  name = name:gsub('%-+', '-')
  name = name:gsub('^%-+', ''):gsub('%-+$', '')
  if name == '' then
    name = 'album'
  end
  if #name > 60 then
    name = name:sub(1, 60)
  end
  return name
end

local function formatCount(count)
  return string.format('%d', count or 0)
end

local function plural(count, singular, pluralForm)
  if count == 1 then
    return string.format('%d %s', count, singular)
  end
  return string.format('%d %s', count, pluralForm or (singular .. 's'))
end

local function isDirectory(path)
  local ok, kind = taskPcall(function() return LrFileUtils.exists(path) end)
  return ok and kind == 'directory'
end

local function exists(path)
  local ok, kind = taskPcall(function() return LrFileUtils.exists(path) end)
  return ok and kind ~= false
end

local function ensureDirectory(path)
  if isDirectory(path) then
    return true
  end
  taskPcall(function() LrFileUtils.createAllDirectories(path) end)
  if isDirectory(path) then
    return true
  end
  taskPcall(function() LrFileUtils.createDirectory(path) end)
  return isDirectory(path)
end

local function readText(path)
  local ok, contents = taskPcall(function() return LrFileUtils.readFile(path) end)
  if ok and type(contents) == 'string' then
    return contents
  end
  if type(io) ~= 'table' or type(io.open) ~= 'function' then
    return nil, 'file reading is unavailable'
  end
  local handle = io.open(path, 'rb')
  if not handle then
    return nil, 'cannot open ' .. path
  end
  local data = handle:read('*a')
  handle:close()
  if type(data) ~= 'string' then
    return nil, 'cannot read ' .. path
  end
  return data
end

local writeSequence = 0
local STAGING_PREFIX = '.conrod-write-'

-- Reserve a staging folder on the same volume as the inbox. Only the writer
-- that created it may use it, even if two Lightroom processes start together.
-- A package is published only after the complete file has been closed.
local function writeTextAtomic(directory, name, text)
  if type(io) ~= 'table' or type(io.open) ~= 'function' then
    return nil, 'file writing is unavailable'
  end
  local staging
  for _ = 1, 100 do
    writeSequence = writeSequence + 1
    local leaf = string.format('%s%d-%d', STAGING_PREFIX, os.time(), writeSequence)
    local path = LrPathUtils.child(directory, leaf)
    local ok, made = LrFileUtils.createAllDirectories(path)
    if not ok then
      return nil, string.format('cannot create staging folder (%s)', tostring(made))
    end
    if made then
      staging = path
      break
    end
  end
  if not staging then
    return nil, 'cannot reserve a staging folder'
  end
  local temporaryPath = LrPathUtils.child(staging, 'package.tmp')
  local function clean()
    taskPcall(function() LrFileUtils.delete(staging) end)
  end
  local handle, openError = io.open(temporaryPath, 'wb')
  if not handle then
    clean()
    return nil, string.format('cannot write %s (%s)', temporaryPath, tostring(openError))
  end
  local wrote, writeError = taskPcall(function()
    assert(handle:write(text))
  end)
  local closed, closeError = handle:close()
  if not wrote or not closed then
    clean()
    return nil, string.format('write failed (%s)', tostring(writeError or closeError))
  end
  local basePath = LrPathUtils.child(directory, name)
  local failure
  for _ = 1, 100 do
    local finalPath = LrFileUtils.chooseUniqueFileName(basePath)
    local called, moved, moveError = taskPcall(LrFileUtils.move, temporaryPath, finalPath)
    if called and moved then
      clean()
      return finalPath
    end
    failure = moveError or moved
    if not exists(finalPath) then
      break
    end
  end
  clean()
  return nil, string.format('rename failed (%s)', tostring(failure))
end

-- Lists a directory without ever breaking out of the LrFileUtils iterator
-- (the SDK requires the loop to run to completion).
local function listDirectory(directory)
  local entries = {}
  if not isDirectory(directory) then
    return entries
  end
  taskPcall(function()
    for entry in LrFileUtils.directoryEntries(directory) do
      entries[#entries + 1] = entry
    end
  end)
  local result = {}
  for _, entry in ipairs(entries) do
    local path = entry
    if not path:find('[/\\]') then
      path = LrPathUtils.child(directory, entry)
    end
    result[#result + 1] = path
  end
  return result
end

-- Normal failures clean their own files. Reap staging files left by a crash
-- on a later send, without touching published packages or legacy backups.
local function cleanStaleWrites(directory)
  local cutoff = os.time() - 86400
  for _, path in ipairs(listDirectory(directory)) do
    local leaf = LrPathUtils.leafName(path)
    local stamp = tonumber(leaf:match('^%.conrod%-write%-(%d+)%-%d+$'))
    if stamp and stamp < cutoff and isDirectory(path) then
      local part = LrPathUtils.child(path, 'package.tmp')
      taskPcall(function()
        if LrFileUtils.exists(part) == 'file' then
          LrFileUtils.delete(part)
        end
        if LrFileUtils.isEmptyDirectory(path) then
          LrFileUtils.delete(path)
        end
      end)
    end
  end
end

local function fileModifiedUnix(path)
  local ok, attributes = taskPcall(function() return LrFileUtils.fileAttributes(path) end)
  if ok and type(attributes) == 'table' and type(attributes.fileModificationDate) == 'number' then
    return attributes.fileModificationDate + LR_EPOCH_OFFSET
  end
  return nil
end

local function utcOffsetSeconds()
  local now = os.time()
  local asLocal = os.time(os.date('*t', now))
  local asUtc = os.time(os.date('!*t', now))
  if not asLocal or not asUtc then
    return 0
  end
  return asLocal - asUtc
end

local function isoToUnix(text)
  if type(text) ~= 'string' then
    return nil
  end
  local y, month, day, hour, minute, second =
    text:match('^(%d%d%d%d)%-(%d%d)%-(%d%d)T(%d%d):(%d%d):(%d%d)')
  if not y then
    return nil
  end
  local parts = {
    year = tonumber(y),
    month = tonumber(month),
    day = tonumber(day),
    hour = tonumber(hour),
    min = tonumber(minute),
    sec = tonumber(second),
    isdst = false,
  }
  local asLocal = os.time(parts)
  if not asLocal then
    return nil
  end
  return asLocal + utcOffsetSeconds()
end

local function humanAge(seconds)
  if not seconds or seconds < 0 then
    return 'age unknown'
  end
  if seconds < 90 then
    return 'just now'
  end
  local minutes = math.floor(seconds / 60)
  if minutes < 60 then
    return string.format('%d min ago', minutes)
  end
  local hours = math.floor(minutes / 60)
  if hours < 48 then
    return string.format('%d h ago', hours)
  end
  return string.format('%d d ago', math.floor(hours / 24))
end

local function startProgress(context, title)
  local ok, scope = taskPcall(function()
    return LrProgressScope({
      title = title,
      functionContext = context,
    })
  end)
  if ok and type(scope) == 'table' then
    return scope
  end
  return {
    isCanceled = function() return false end,
    setPortionComplete = function() end,
    setCaption = function() end,
    setIndeterminate = function() end,
    done = function() end,
  }
end

--- Locations ----------------------------------------------------------------

local function homeFolder()
  local ok, value = taskPcall(function() return LrPathUtils.getStandardFilePath('home') end)
  if ok and type(value) == 'string' and value ~= '' then
    return value
  end
  return nil
end

local function bridgeRoot()
  local home = homeFolder()
  if not home then
    error('Lightroom did not say where your user folder is, so the Conrod '
      .. 'folder cannot be found', 0)
  end
  return LrPathUtils.child(LrPathUtils.child(home, '.conrod'), 'bridge')
end

local FOLDER_NAMES = { 'in', 'out', 'done', 'failed' }

local function bridgeFolders(root)
  local folders = {}
  for _, name in ipairs(FOLDER_NAMES) do
    folders[name] = LrPathUtils.child(root, name)
  end
  return folders
end

--- Metadata -----------------------------------------------------------------

-- Batch read with per-photo fallback: a key some Lightroom builds refuse
-- never breaks the whole read, and an unset value is not mistaken for a
-- refused key.
local function metadataReader(catalog, photos, keys)
  local supported = {}
  local probe = photos[1]
  for _, key in ipairs(keys) do
    local ok = taskPcall(function() return probe:getRawMetadata(key) end)
    supported[key] = ok
  end

  local metadata = nil
  local okBatch = taskPcall(function()
    metadata = catalog:batchGetRawMetadata(photos, keys)
  end)
  if not okBatch or type(metadata) ~= 'table' then
    metadata = nil
    local accepted = {}
    for _, key in ipairs(keys) do
      if supported[key] then
        accepted[#accepted + 1] = key
      end
    end
    if #accepted > 0 then
      taskPcall(function()
        metadata = catalog:batchGetRawMetadata(photos, accepted)
      end)
    end
  end

  return function(photo, key)
    if metadata then
      local row = metadata[photo]
      if type(row) == 'table' and supported[key] then
        return row[key]
      end
    end
    local ok, value = taskPcall(function() return photo:getRawMetadata(key) end)
    if ok then
      return value
    end
    return nil
  end
end

local function toRating(raw)
  local value = tonumber(raw)
  if value == nil then
    return nil
  end
  value = math.floor(value + 0.5)
  if value < 0 then
    value = 0
  elseif value > 5 then
    value = 5
  end
  return value
end

local function toPick(raw)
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

-- True when the photo has a colour or a custom label. A photo with none
-- reports 'gray'; a custom label reads back as 'white'.
local function hasColourLabel(raw)
  if type(raw) ~= 'string' then
    return false
  end
  local name = raw:lower()
  return not (name == '' or name == 'none' or name == 'gray' or name == 'grey')
end

local function toLabel(raw)
  if type(raw) ~= 'string' then
    return nil
  end
  local name = raw:lower()
  -- 'gray' (and 'grey', 'none' and an empty string) is how Lightroom
  -- reports "no label"; a photo without a colour reports 'gray'.
  if name == '' or name == 'none' or name == 'grey' or name == 'gray' then
    return nil
  end
  if COLORS[name] then
    return name
  end
  return nil
end

--- Sending flags ------------------------------------------------------------

local function activeSource(catalog)
  local ok, sources = taskPcall(function() return catalog:getActiveSources() end)
  if not ok or type(sources) ~= 'table' or #sources == 0 then
    return nil, nil
  end
  local source = sources[1]
  if type(source) ~= 'table' then
    return nil, nil
  end
  local name = nil
  local okName, value = taskPcall(function() return source:getName() end)
  if okName and type(value) == 'string' and value ~= '' then
    name = value
  end
  local folderPath = nil
  local okPath, path = taskPcall(function() return source:getPath() end)
  if okPath and type(path) == 'string' and path ~= '' then
    folderPath = path
  end
  return name, folderPath
end

local function commonParent(paths)
  local common = nil
  for _, path in ipairs(paths) do
    local parent = LrPathUtils.parent(path)
    if not parent then
      return nil
    end
    if common == nil then
      common = parent
    elseif normalizePath(common) ~= normalizePath(parent) then
      return nil
    end
  end
  return common
end

local function albumFor(catalog, entries)
  local label, folderPath = activeSource(catalog)
  local paths = {}
  for _, entry in ipairs(entries) do
    paths[#paths + 1] = entry.path
  end
  local common = commonParent(paths)
  local root = folderPath or common
  if not label then
    if root then
      label = LrPathUtils.leafName(root)
    end
  end
  if not label or label == '' then
    label = 'Lightroom'
  end
  if not root then
    root = ''
  end
  return label, root
end

local function buildPackage(label, root, entries)
  local photos = {}
  for index, entry in ipairs(entries) do
    photos[index] = {
      path = entry.path,
      rating = entry.rating or Json.null,
      pick = entry.pick or Json.null,
      label = entry.label or Json.null,
    }
  end
  return {
    format = FORMAT,
    version = FORMAT_VERSION,
    direction = 'to-conrod',
    album = {
      label = label,
      root = (root ~= '' and root) or nil,
    },
    created_at = os.date('!%Y-%m-%dT%H:%M:%SZ'),
    producer = {
      app = 'conrod-bridge',
      version = PLUGIN_VERSION,
    },
    photos = photos,
  }
end

local function sendFlags(context)
  local catalog = LrApplication.activeCatalog()
  local photos = catalog:getTargetPhotos()
  if type(photos) ~= 'table' or #photos == 0 then
    LrDialogs.message('Conrod Bridge',
      'No photos to send. Select photos in the Library, or open a folder or collection.',
      'warning')
    return
  end

  local read = metadataReader(catalog, photos, {
    'path', 'rating', 'pickStatus', 'colorNameForLabel', 'fileName',
    'dateTimeOriginal', 'isVirtualCopy',
  })

  local progress = startProgress(context, 'Reading Lightroom flags')
  progress:setCaption(plural(#photos, 'photo'))

  -- One entry per file: when a virtual copy and its master are both selected,
  -- keep the master (same rule the apply direction uses). Duplicate paths
  -- would make conrod's path matching ambiguous.
  local byPath, order = {}, {}
  local skipped = 0
  for index, photo in ipairs(photos) do
    local path = read(photo, 'path')
    if type(path) == 'string' and path ~= '' then
      local key = normalizePath(path)
      local existing = byPath[key]
      local isCopy = read(photo, 'isVirtualCopy') and true or false
      if not existing then
        byPath[key] = {
          isCopy = isCopy,
          entry = {
            path = path,
            rating = toRating(read(photo, 'rating')),
            pick = toPick(read(photo, 'pickStatus')),
            label = toLabel(read(photo, 'colorNameForLabel')),
          },
        }
        order[#order + 1] = key
      elseif existing.isCopy and not isCopy then
        existing.isCopy = false
        existing.entry = {
          path = path,
          rating = toRating(read(photo, 'rating')),
          pick = toPick(read(photo, 'pickStatus')),
          label = toLabel(read(photo, 'colorNameForLabel')),
        }
      end
    else
      skipped = skipped + 1
    end
    if index % 200 == 0 then
      progress:setPortionComplete(index, #photos)
      LrTasks.yield()
    end
  end
  progress:done()

  local entries = {}
  for _, key in ipairs(order) do
    entries[#entries + 1] = byPath[key].entry
  end

  if #entries == 0 then
    LrDialogs.message('Conrod Bridge',
      'None of the selected photos exposes a file path, so there is nothing to send.',
      'warning')
    return
  end

  -- Deterministic package content: sort by normalised path.
  table.sort(entries, function(a, b)
    return normalizePath(a.path) < normalizePath(b.path)
  end)

  local label, root = albumFor(catalog, entries)
  local envelope = buildPackage(label, root, entries)
  local text = Json.encode(envelope)

  local folders = bridgeFolders(bridgeRoot())
  if not ensureDirectory(folders['in']) then
    error('cannot create ' .. folders['in'])
  end
  cleanStaleWrites(folders['in'])
  local fileName = string.format('%s-%d.json', filePart(label), os.time())
  local written, writeError = writeTextAtomic(folders['in'], fileName, text)
  if not written then
    error(writeError or 'the package could not be written')
  end

  local picked, rejected, rated = 0, 0, 0
  for _, entry in ipairs(entries) do
    if entry.pick == 1 then
      picked = picked + 1
    elseif entry.pick == -1 then
      rejected = rejected + 1
    end
    if entry.rating and entry.rating > 0 then
      rated = rated + 1
    end
  end

  local lines = {
    string.format('Wrote %s (%d picked, %d rejected, %d rated)',
      plural(#entries, 'flag'), picked, rejected, rated),
    '',
    string.format('Album: %s', label),
    string.format('Folder: %s', root ~= '' and root or '(mixed)'),
    string.format('File: %s', written),
  }
  if skipped > 0 then
    lines[#lines + 1] = string.format('Skipped %s without a file path.', plural(skipped, 'photo'))
  end
  LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'info')
end

--- Packets from conrod ------------------------------------------------------

local function parsePackage(path)
  local info = { path = path, name = LrPathUtils.leafName(path) }
  local text, readError = readText(path)
  if not text then
    info.error = readError or 'the file could not be read'
    info.created = fileModifiedUnix(path) or 0
    return info
  end
  local data, decodeError = Json.decode(text)
  if type(data) ~= 'table' then
    info.error = decodeError or 'the file is not a JSON object'
    info.created = fileModifiedUnix(path) or 0
    return info
  end
  info.data = data
  info.created = isoToUnix(data.created_at) or fileModifiedUnix(path) or 0
  if type(data.album) == 'table' and type(data.album.label) == 'string' then
    info.label = data.album.label
  end
  if type(data.photos) == 'table' then
    info.count = #data.photos
  end
  local kind = data.kind
  if kind == Json.null then
    kind = nil
  end
  if type(kind) == 'string' then
    info.kind = kind
  end
  info.isPreset = kind == 'preset'
  if info.isPreset and type(data.preset) == 'table'
    and data.preset ~= Json.null and type(data.preset.name) == 'string' then
    info.presetName = data.preset.name
  end
  if type(data.version) == 'number' then
    info.version = data.version
  end
  return info
end

local function listPackages(folders)
  local packages = {}
  for _, path in ipairs(listDirectory(folders['out'])) do
    if LrPathUtils.leafName(path):lower():match('%.json$') then
      packages[#packages + 1] = parsePackage(path)
    end
  end
  table.sort(packages, function(a, b)
    if a.created ~= b.created then
      return a.created > b.created
    end
    return a.name < b.name
  end)
  return packages
end

local function packageAge(package)
  if not package.created or package.created <= 0 then
    return 'age unknown'
  end
  return humanAge(os.time() - package.created)
end

local function packageDescription(package)
  local label = package.label or package.name
  if package.error and not package.data then
    return string.format('%s -- unreadable -- %s', label, packageAge(package))
  end
  if package.isPreset then
    return string.format('%s -- preset %s -- %s -- %s',
      label, package.presetName or '(unnamed preset)',
      plural(package.count or 0, 'photo'), packageAge(package))
  end
  return string.format('%s -- %s -- %s',
    label, plural(package.count or 0, 'photo'), packageAge(package))
end

-- Returns true plus the package kind ('verdicts' or 'preset') on success, or
-- nil plus a reason. Version 1 verdict packages carry no kind (or the kind
-- "verdicts"); version 2 packages must carry kind "preset". Anything else,
-- and any higher version, is refused so a package can never reach the wrong
-- path: a verdict package never applies a preset, and a preset package never
-- writes ratings, picks, labels, keywords or collections.
local function validatePackage(data)
  if type(data) ~= 'table' then
    return nil, 'the package is not a JSON object'
  end
  if data.format ~= FORMAT then
    return nil, string.format('unknown format %q (expected %q)',
      tostring(data.format), FORMAT)
  end
  local version = data.version
  if type(version) ~= 'number' or version % 1 ~= 0 then
    return nil, string.format('version %s is missing or not an integer', tostring(version))
  end
  if version > MAX_PACKAGE_VERSION then
    return nil, string.format('package version %d is newer than this plug-in supports (%d)',
      version, MAX_PACKAGE_VERSION)
  end
  if version < 1 then
    return nil, string.format('package version %d is not supported', version)
  end
  if data.direction ~= 'to-lightroom' then
    return nil, string.format('direction is %q, expected "to-lightroom"',
      tostring(data.direction))
  end
  if type(data.photos) ~= 'table' then
    return nil, 'photos is missing or not an array'
  end
  local kind = data.kind
  if kind == Json.null then
    kind = nil
  end
  if version == 1 then
    if kind == nil or kind == 'verdicts' then
      return true, 'verdicts'
    end
    if kind == 'preset' then
      return nil, 'kind "preset" needs package version 2, this package is version 1'
    end
    return nil, string.format('unknown kind %q for a version 1 package (expected verdicts)',
      tostring(kind))
  end
  -- version == 2
  if kind == 'preset' then
    return true, 'preset'
  end
  if kind == nil then
    return nil, 'version 2 packages must have kind "preset", this package has no kind'
  end
  return nil, string.format('version 2 packages must have kind "preset", got kind %q',
    tostring(kind))
end

-- Reads the preset block of a version 2 package. JSON null decodes to
-- Json.null, so group and file may be nil, Json.null or a string; the
-- name must be a non-empty string; the uuid is ignored. include_edited
-- counts only when it is exactly true. Returns a preset table plus the flag, or nil plus a reason.
local function presetFromPackage(data)
  local preset = data.preset
  if type(preset) ~= 'table' or preset == Json.null then
    return nil, 'preset is missing or not an object'
  end
  if type(preset.name) ~= 'string' or trim(preset.name) == '' then
    return nil, 'preset.name is missing or not a string'
  end
  local function optionalText(value, field)
    if value == nil or value == Json.null then
      return nil, nil
    end
    if type(value) ~= 'string' then
      return nil, string.format('%s is not a string or null', field)
    end
    if value == '' then
      return nil, nil
    end
    return value, nil
  end
  local group, groupProblem = optionalText(preset.group, 'preset.group')
  if groupProblem then
    return nil, groupProblem
  end
  local file, fileProblem = optionalText(preset.file, 'preset.file')
  if fileProblem then
    return nil, fileProblem
  end
  return {
    name = preset.name,
    group = group,
    file = file,
  }, data.include_edited == true
end

local function packageCollection(data)
  local name = data.collection
  if type(name) ~= 'string' then
    return nil
  end
  name = trim(name)
  if name == '' then
    return nil
  end
  return name
end

-- Masters only: a virtual copy shares its master's path, and a verdict written
-- to the master is the one the photographer sees in the Library. When withVideo
-- is set, a second table keyed the same way marks the paths that are videos,
-- so a preset package can count them instead of trying to develop them.
local function buildPhotoMap(catalog, progress, withVideo)
  local photos = catalog:getAllPhotos()
  local byPath, videoByPath = {}, {}
  if type(photos) ~= 'table' then
    return byPath, videoByPath
  end
  local keys = { 'path', 'isVirtualCopy' }
  if withVideo then
    keys[#keys + 1] = 'isVideo'
  end
  local read = metadataReader(catalog, photos, keys)
  for index, photo in ipairs(photos) do
    local ok, isCopy =
      taskPcall(function() return read(photo, 'isVirtualCopy') end)
    if not ok or not isCopy then
      local path = read(photo, 'path')
      if type(path) == 'string' and path ~= '' then
        local key = normalizePath(path)
        if byPath[key] == nil then
          byPath[key] = photo
          if withVideo and read(photo, 'isVideo') then
            videoByPath[key] = true
          end
        end
      end
    end
    if index % 1000 == 0 then
      if progress then
        if progress:isCanceled() then
          return byPath, videoByPath
        end
        progress:setCaption(string.format('Reading catalog paths (%d)', index))
      end
      LrTasks.yield()
    end
  end
  return byPath, videoByPath
end

local function keywordsOf(entry)
  local keywords = entry.keywords
  if keywords == nil or keywords == Json.null then
    return nil, nil
  end
  if type(keywords) ~= 'table' then
    return nil, 'keywords is not an array'
  end
  local names = {}
  for _, value in ipairs(keywords) do
    if type(value) ~= 'string' then
      return nil, 'keywords contains a non-string'
    end
    local name = trim(value)
    if name ~= '' then
      names[#names + 1] = name
    end
  end
  return names, nil
end

-- Lightroom reports a refused value only when the write block ENDS, names
-- no photo, and undoes the whole block. So every value is checked here,
-- before any block starts, against what Lightroom accepts: stars 0 to 5
-- (0 is written as nil, see writeMarks), a flag of -1, 0 or 1, one of the
-- five colour names. Returns a reason, or nil when all is acceptable.
local function valueProblem(rating, pick, label)
  if rating ~= nil then
    if type(rating) ~= 'number' or rating % 1 ~= 0 or rating < 0 or rating > 5 then
      return 'rating is not an integer 0-5'
    end
  end
  if pick ~= nil then
    if type(pick) ~= 'number' or (pick ~= -1 and pick ~= 0 and pick ~= 1) then
      return 'pick is not -1, 0 or 1'
    end
  end
  if label ~= nil then
    if type(label) ~= 'string' or not COLORS[label] then
      return 'label is not a colour name'
    end
  end
  return nil
end

local function classifyEntry(entry, byPath)
  local kind = type(entry)
  if kind ~= 'table' then
    return { status = 'skipped', reason = 'entry is not an object' }
  end
  local path = entry.path
  if type(path) ~= 'string' or path == '' then
    return { status = 'skipped', reason = 'entry has no path' }
  end

  local rating, pick, label = entry.rating, entry.pick, entry.label
  if rating == Json.null then
    rating = nil
  end
  if pick == Json.null then
    pick = nil
  end
  if label == Json.null then
    label = nil
  end
  if type(label) == 'string' then
    label = label:lower()
  end
  local problem = valueProblem(rating, pick, label)
  if problem then
    return { status = 'skipped', path = path, reason = problem }
  end

  local keywords, keywordProblem = keywordsOf(entry)
  if keywordProblem then
    return { status = 'skipped', path = path, reason = keywordProblem }
  end

  local photo = byPath[normalizePath(path)]
  if not photo then
    return { status = 'missing', path = path }
  end

  local hasVerdict = rating ~= nil or pick ~= nil or label ~= nil
    or (keywords and #keywords > 0)
  if not hasVerdict then
    return { status = 'skipped', path = path, reason = 'no verdict' }
  end

  return {
    status = 'matched',
    path = path,
    photo = photo,
    rating = rating,
    pick = pick,
    label = label,
    keywords = keywords,
  }
end

local function classifyEntries(entries, byPath)
  local matched, missing, skipped = {}, {}, {}
  for _, entry in ipairs(entries) do
    local result = classifyEntry(entry, byPath)
    if result.status == 'matched' then
      matched[#matched + 1] = result
    elseif result.status == 'missing' then
      missing[#missing + 1] = result
    else
      skipped[#skipped + 1] = result
    end
  end
  return matched, missing, skipped
end

-- getChildCollectionSets() can also return smart collections, which are
-- not ours and cannot hold collections: only a real set counts.
local function isRealCollection(candidate)
  if type(candidate) ~= 'table' then
    return false
  end
  if type(candidate.isSmartCollection) == 'function' then
    local ok, smart = taskPcall(function() return candidate:isSmartCollection() end)
    if not ok or smart then
      return false
    end
  end
  return true
end

local function findOrCreateCollectionSet(catalog)
  local ok, sets = taskPcall(function() return catalog:getChildCollectionSets() end)
  if ok and type(sets) == 'table' then
    for _, candidate in ipairs(sets) do
      local okName, name = taskPcall(function() return candidate:getName() end)
      if okName and name == COLLECTION_SET_NAME and isRealCollection(candidate)
        and type(candidate.getChildCollections) == 'function' then
        return candidate
      end
    end
  end
  local created, result = taskPcall(function()
    return catalog:createCollectionSet(COLLECTION_SET_NAME, nil, true)
  end)
  if created then
    return result
  end
  return nil
end

local function findOrCreateCollection(catalog, name)
  local set = findOrCreateCollectionSet(catalog)
  if not set then
    return nil
  end
  local ok, children = taskPcall(function() return set:getChildCollections() end)
  if ok and type(children) == 'table' then
    for _, candidate in ipairs(children) do
      local okName, childName = taskPcall(function() return candidate:getName() end)
      if okName and childName == name and isRealCollection(candidate) then
        return candidate
      end
    end
  end
  local created, result = taskPcall(function()
    return catalog:createCollection(name, set, true)
  end)
  if created then
    return result
  end
  return nil
end

local function keywordFor(catalog, name, cache)
  if cache[name] ~= nil then
    return cache[name]
  end
  local ok, keyword = taskPcall(function()
    return catalog:createKeyword(name, {}, true, nil, true)
  end)
  if not ok or not keyword then
    taskPcall(function()
      keyword = catalog:createKeyword(name, {}, true, nil, false)
    end)
  end
  if keyword then
    cache[name] = keyword
  end
  return keyword
end

-- Writes one photo's marks. Never clears anything it was not told to, and
-- never sends Lightroom a value it refuses: "no stars" is nil (0 is refused),
-- a flag is -1, 0 or 1, a colour is one of the five names. What clears a
-- colour is not known, so a colour is never cleared. The caller checked every
-- value in classifyEntry before the block starts.
--
-- Conrod never clears a choice the photographer made by hand unless asked:
-- a rating, flag or colour label is only written when the photo has none,
-- unless overwrite says to replace it; a rating of 0 only removes stars
-- when replacing is allowed and the photo has stars.
local function writeMarks(catalog, item, keywordCache, overwrite)
  local photo = item.photo
  local function current(key)
    local ok, value = taskPcall(function() return photo:getRawMetadata(key) end)
    if ok then
      return value
    end
    return nil
  end
  if item.rating ~= nil then
    local hasStars = (tonumber(current('rating')) or 0) > 0
    if item.rating > 0 then
      if overwrite.rating or not hasStars then
        photo:setRawMetadata('rating', item.rating)
      end
    elseif overwrite.rating and hasStars then
      photo:setRawMetadata('rating', nil)
    end
  end
  if item.pick ~= nil then
    local pick = toPick(current('pickStatus')) or 0
    if overwrite.pick then
      if pick ~= item.pick then
        photo:setRawMetadata('pickStatus', item.pick)
      end
    elseif item.pick ~= 0 and pick == 0 then
      photo:setRawMetadata('pickStatus', item.pick)
    end
  end
  if item.label ~= nil
    and (overwrite.label or not hasColourLabel(current('colorNameForLabel')))
  then
    photo:setRawMetadata('colorNameForLabel', item.label)
  end
  for _, name in ipairs(item.keywords or {}) do
    local keyword = keywordFor(catalog, name, keywordCache)
    if keyword then
      photo:addKeyword(keyword)
    end
  end
end

-- One write block for these items. Returns the block status, its technical
-- cause, and how many picked photos went into the collection.
local function writeVerdictBlock(catalog, items, collectionName, keywordCache, overwrite)
  local added, collectionError = 0, nil
  local status, cause = runWriteBlock(catalog, 'Conrod verdicts', function()
    added, collectionError = 0, nil
    for _, item in ipairs(items) do
      writeMarks(catalog, item, keywordCache, overwrite)
    end
    if collectionName then
      local picked = {}
      for _, item in ipairs(items) do
        if item.pick == 1 then
          picked[#picked + 1] = item.photo
        end
      end
      if #picked > 0 then
        local collection = findOrCreateCollection(catalog, collectionName)
        if collection then
          collection:addPhotos(picked)
          added = added + #picked
        else
          collectionError =
            string.format('could not create the collection %q', collectionName)
        end
      end
    end
  end)
  return status, cause, added, collectionError
end

-- Applies one chunk inside a single write block. Lightroom ends the whole
-- block when it refuses one photo's value and undoes everything in it, so a
-- chunk that ends that way is not counted and is tried again one photo at a
-- time in separate small blocks: the photos Lightroom accepts are applied,
-- the one it refuses is counted as failed, nothing is lost silently. Counts
-- are merged only for blocks that executed. A block that never ran means
-- Lightroom was busy: that stops the run.
local function applyChunk(catalog, chunk, collectionName, keywordCache, result, overwrite)
  overwrite = overwrite or {}
  local sendable = {}
  for _, item in ipairs(chunk) do
    local problem = valueProblem(item.rating, item.pick, item.label)
    if problem then
      result.failed = result.failed + 1
      result.problems[#result.problems + 1] =
        string.format('%s: %s', LrPathUtils.leafName(item.path), problem)
    else
      sendable[#sendable + 1] = item
    end
  end
  chunk = sendable
  if #chunk == 0 then
    return
  end
  local status, cause, added, collectionError =
    writeVerdictBlock(catalog, chunk, collectionName, keywordCache, overwrite)
  if status == 'busy' then
    busyError(cause)
  end
  if status == 'executed' then
    result.applied = result.applied + #chunk
    result.addedToCollection = result.addedToCollection + added
    if collectionError then
      result.collectionError = collectionError
    end
    return
  end
  result.retriedSingly = (result.retriedSingly or 0) + #chunk
  -- Keywords created in the undone block no longer exist.
  for name in pairs(keywordCache) do
    keywordCache[name] = nil
  end
  for _, item in ipairs(chunk) do
    local single, singleCause, singleAdded, singleCollectionError =
      writeVerdictBlock(catalog, { item }, collectionName, keywordCache, overwrite)
    if single == 'busy' then
      busyError(singleCause)
    elseif single == 'executed' then
      result.applied = result.applied + 1
      result.addedToCollection = result.addedToCollection + singleAdded
      if singleCollectionError then
        result.collectionError = singleCollectionError
      end
    else
      result.failed = result.failed + 1
      result.problems[#result.problems + 1] =
        string.format('%s: %s', LrPathUtils.leafName(item.path), singleCause)
    end
  end
end

local function applyMatched(catalog, matched, collectionName, progress, overwrite)
  local result = {
    applied = 0,
    failed = 0,
    addedToCollection = 0,
    problems = {},
    stopped = nil,
    collectionError = nil,
  }
  local keywordCache = {}
  local index = 1
  while index <= #matched do
    if progress:isCanceled() then
      result.stopped = 'canceled'
      return result
    end
    local last = math.min(index + CHUNK_SIZE - 1, #matched)
    local chunk = {}
    for position = index, last do
      chunk[#chunk + 1] = matched[position]
    end

    local ok, problem = taskPcall(function()
      applyChunk(catalog, chunk, collectionName, keywordCache, result, overwrite)
    end)
    if not ok then
      result.stopped = string.format('write access failed: %s', tostring(problem))
      return result
    end

    index = last + 1
    progress:setPortionComplete(index - 1, #matched)
    progress:setCaption(string.format('%d of %s', math.min(index - 1, #matched), plural(#matched, 'photo')))
    LrTasks.yield()
  end
  return result
end

local function moveToFolder(package, folders, folderName, suffix)
  local directory = folders[folderName]
  if not ensureDirectory(directory) then
    return nil, 'cannot create ' .. directory
  end
  local base = package.name:gsub('%.[jJ][sS][oO][nN]$', '')
  local stamp = os.time()
  local target = LrPathUtils.child(directory, string.format('%s.%d%s', base, stamp, suffix))
  local counter = 1
  while exists(target) do
    counter = counter + 1
    target = LrPathUtils.child(directory,
      string.format('%s.%d-%d%s', base, stamp, counter, suffix))
  end
  local ok, moved, problem = taskPcall(function() return LrFileUtils.move(package.path, target) end)
  if ok and moved ~= false and exists(target) then
    return target
  end
  return nil, tostring(problem or moved or 'the file could not be moved')
end

local function failPackage(package, folders, reason)
  local target, problem = moveToFolder(package, folders, 'failed', '.failed')
  local lines = {
    string.format('This package cannot be applied:'),
    '',
    reason,
    '',
  }
  if target then
    lines[#lines + 1] = 'Moved to:'
    lines[#lines + 1] = target
  else
    lines[#lines + 1] = 'It could not be moved to the failed folder:'
    lines[#lines + 1] = tostring(problem)
  end
  LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'warning')
end

--- Preset packages (version 2) ------------------------------------------------
--
-- A preset package names an existing Lightroom preset and a list of photo
-- paths. The settings always come from Lightroom's own preset object; this
-- plug-in never builds settings from the preset file itself.

-- The folder Lightroom lists a preset file in when the file has no group.
local DEFAULT_PRESET_GROUP = 'User Presets'

-- Finds the preset Lightroom already has by exact name and group (the
-- folder name); no group means the folder "User Presets". Lightroom's own
-- preset ids are not the ids inside the preset files, so they are never
-- used. Returns the preset, or nil plus 'notfound' or 'ambiguous' when there
-- is not exactly one match, or plus 'unreadable' and a detail when a
-- folder's presets cannot be read: a folder that fails must never be quietly
-- skipped, or a preset could look unique, or missing, when it is neither.
local function findDevelopPreset(presetInfo)
  local wantedGroup = presetInfo.group or DEFAULT_PRESET_GROUP
  local okFolders, folders = taskPcall(function()
    return LrApplication.developPresetFolders()
  end)
  if not okFolders then
    return nil, 'unreadable', tostring(folders)
  end
  if type(folders) ~= 'table' then
    return nil, 'unreadable', 'Lightroom returned no preset folder list'
  end

  local candidates = {}
  local seen = {}
  local unreadableProblem = nil
  local function visit(folder, depth)
    if folder == nil or seen[folder] or unreadableProblem then
      return
    end
    seen[folder] = true
    local folderName = nil
    local okName, name = taskPcall(function() return folder:getName() end)
    if okName and type(name) == 'string' then
      folderName = name
    end
    local okPresets, presets =
      taskPcall(function() return folder:getDevelopPresets() end)
    if not okPresets then
      unreadableProblem = string.format('folder %s: %s',
        folderName or '(unnamed folder)', tostring(presets))
      return
    end
    if type(presets) ~= 'table' then
      unreadableProblem = string.format('folder %s returned no preset list',
        folderName or '(unnamed folder)')
      return
    end
    for _, preset in ipairs(presets) do
      local okPresetName, presetName =
        taskPcall(function() return preset:getName() end)
      if okPresetName and presetName == presetInfo.name then
        local groupName = folderName
        if groupName == nil then
          local okParent, parent =
            taskPcall(function() return preset:getParent() end)
          if okParent and parent ~= nil then
            local okParentName, parentName =
              taskPcall(function() return parent:getName() end)
            if okParentName and type(parentName) == 'string' then
              groupName = parentName
            end
          end
        end
        if groupName == wantedGroup then
          candidates[#candidates + 1] = preset
        end
      end
    end
    -- The documented folder API lists direct presets only. If a build also
    -- exposes child folders, walk them too; this is guarded and optional.
    if depth < 8 then
      local okChildFn, childFn =
        taskPcall(function() return folder.getChildFolders end)
      if okChildFn and type(childFn) == 'function' then
        local okChildren, children =
          taskPcall(function() return folder:getChildFolders() end)
        if okChildren and type(children) == 'table' then
          for _, child in ipairs(children) do
            visit(child, depth + 1)
          end
        end
      end
    end
  end
  for _, folder in ipairs(folders) do
    visit(folder, 0)
  end

  if unreadableProblem then
    return nil, 'unreadable', unreadableProblem
  end
  if #candidates == 1 then
    return candidates[1]
  end
  if #candidates > 1 then
    return nil, 'ambiguous'
  end
  return nil, 'notfound'
end

-- The set of photos that already have adjustments, found with the catalog
-- search. The SDK documents "hasAdjustments" as a Boolean criterion, the
-- Boolean operations as "isTrue" and "isFalse", and every criterion table
-- as holding criteria, operation and value, so the search is:
--   catalog:findPhotos { searchDesc = {
--     criteria = "hasAdjustments", operation = "isTrue", value = true } }
-- Returns nil plus a reason when the search fails or errors; the caller
-- must then stop and change nothing rather than assume photos are unedited.
local function editedPhotos(catalog)
  local ok, found = taskPcall(function()
    return catalog:findPhotos({
      searchDesc = {
        criteria = 'hasAdjustments',
        operation = 'isTrue',
        value = true,
      },
    })
  end)
  if not ok then
    return nil, tostring(found)
  end
  if type(found) ~= 'table' then
    return nil, 'the search returned no photo list'
  end
  -- Keyed by photo object, and also by normalised master path: the same
  -- photo may come back from different calls as a different object. A
  -- virtual copy contributes its object only, never its master's path.
  local byPhoto, byPath = {}, {}
  if #found > 0 then
    local read = metadataReader(catalog, found, { 'path', 'isVirtualCopy' })
    for _, photo in ipairs(found) do
      byPhoto[photo] = true
      local okCopy, isCopy =
        taskPcall(function() return read(photo, 'isVirtualCopy') end)
      if not okCopy or not isCopy then
        local path = read(photo, 'path')
        if type(path) == 'string' and path ~= '' then
          byPath[normalizePath(path)] = true
        end
      end
    end
  end
  return { byPhoto = byPhoto, byPath = byPath }
end

local function classifyPresetEntries(entries, byPath, videoByPath, edited)
  local toApply, editedSkipped, missing, invalid = {}, {}, {}, {}
  for _, entry in ipairs(entries) do
    if type(entry) ~= 'table' or entry == Json.null
      or type(entry.path) ~= 'string' or entry.path == '' then
      local entryPath = nil
      if type(entry) == 'table' and entry ~= Json.null
        and type(entry.path) == 'string' then
        entryPath = entry.path
      end
      invalid[#invalid + 1] =
        { status = 'invalid', path = entryPath, reason = 'entry has no path' }
    else
      local key = normalizePath(entry.path)
      local photo = byPath[key]
      if not photo then
        missing[#missing + 1] = { status = 'missing', path = entry.path }
      elseif videoByPath and videoByPath[key] then
        invalid[#invalid + 1] =
          { status = 'invalid', path = entry.path, reason = 'video' }
      elseif edited and (edited.byPhoto[photo] or edited.byPath[key]) then
        editedSkipped[#editedSkipped + 1] =
          { status = 'skipped', path = entry.path, photo = photo }
      else
        toApply[#toApply + 1] =
          { status = 'matched', path = entry.path, photo = photo }
      end
    end
  end
  return toApply, editedSkipped, missing, invalid
end

-- One write block that gives the preset to these photos.
local function writePresetBlock(catalog, items, preset, presetName)
  return runWriteBlock(catalog, 'Apply Conrod preset: ' .. presetName, function()
    for _, item in ipairs(items) do
      item.photo:applyDevelopPreset(preset, nil)
    end
  end)
end

-- Same rule as applyChunk: a block Lightroom ends is undone as a whole, so
-- it is not counted and is tried again one photo at a time.
local function applyPresetChunk(catalog, chunk, preset, presetName, result)
  local status, cause = writePresetBlock(catalog, chunk, preset, presetName)
  if status == 'busy' then
    busyError(cause)
  end
  if status == 'executed' then
    result.applied = result.applied + #chunk
    return
  end
  result.retriedSingly = (result.retriedSingly or 0) + #chunk
  for _, item in ipairs(chunk) do
    local single, singleCause = writePresetBlock(catalog, { item }, preset, presetName)
    if single == 'busy' then
      busyError(singleCause)
    elseif single == 'executed' then
      result.applied = result.applied + 1
    else
      result.failed = result.failed + 1
      result.problems[#result.problems + 1] = string.format(
        '%s: %s', LrPathUtils.leafName(item.path), singleCause)
    end
  end
end

local function applyPresetMatched(catalog, toApply, preset, presetName, progress)
  local result = { applied = 0, failed = 0, problems = {}, stopped = nil }
  local index = 1
  while index <= #toApply do
    if progress:isCanceled() then
      result.stopped = 'canceled'
      return result
    end
    local last = math.min(index + CHUNK_SIZE - 1, #toApply)
    local chunk = {}
    for position = index, last do
      chunk[#chunk + 1] = toApply[position]
    end

    local ok, problem = taskPcall(function()
      applyPresetChunk(catalog, chunk, preset, presetName, result)
    end)
    if not ok then
      -- The whole chunk was rolled back. Count every photo in it as failed,
      -- never as applied, and stop: earlier chunks keep their counts.
      result.failed = result.failed + #chunk
      result.problems[#result.problems + 1] = string.format(
        'chunk of %s: %s', plural(#chunk, 'photo'), tostring(problem))
      result.stopped = string.format('write access failed: %s', tostring(problem))
      return result
    end

    index = last + 1
    progress:setPortionComplete(index - 1, #toApply)
    progress:setCaption(string.format('%d of %s',
      math.min(index - 1, #toApply), plural(#toApply, 'photo')))
    LrTasks.yield()
  end
  return result
end

local function presetPreflightText(package, presetInfo, includeEdited,
  toApply, editedSkipped, missing, invalid)
  local presetLine = string.format('Preset: %s (group: %s)',
    presetInfo.name, presetInfo.group or DEFAULT_PRESET_GROUP)
  local lines = {
    string.format('Package: %s', package.name),
    string.format('Album:   %s', package.label or '(no album label)'),
    string.format('Age:     %s', packageAge(package)),
    presetLine,
    string.format('Include edited photos: %s', includeEdited and 'yes' or 'no'),
    '',
    string.format('Will get the preset:         %d', #toApply),
    string.format('Skipped because edited:      %d', #editedSkipped),
    string.format('Not in this catalog:         %d', #missing),
    string.format('Videos or invalid entries:   %d', #invalid),
  }
  return table.concat(lines, '\n')
end

local function presetDetailText(toApply, editedSkipped, missing, invalid)
  local lines = {}
  local function addList(title, items, describe, limit)
    if #items == 0 then
      return
    end
    lines[#lines + 1] = ''
    lines[#lines + 1] = title
    for index = 1, math.min(#items, limit or 10) do
      lines[#lines + 1] = '  ' .. describe(items[index])
    end
    if #items > (limit or 10) then
      lines[#lines + 1] =
        string.format('  ... and %d more', #items - (limit or 10))
    end
  end
  addList('Will get the preset:', toApply, function(item)
    return LrPathUtils.leafName(item.path)
  end)
  addList('Skipped because edited:', editedSkipped, function(item)
    return LrPathUtils.leafName(item.path)
  end, 5)
  addList('Not in this catalog:', missing, function(item)
    return item.path
  end, 5)
  addList('Videos or invalid:', invalid, function(item)
    local name = item.path and LrPathUtils.leafName(item.path) or '(no path)'
    return string.format('%s (%s)', name, item.reason or 'invalid')
  end, 5)
  return table.concat(lines, '\n')
end

-- What a re-run does after a partial failure or a cancel. With edited photos
-- excluded, the photos already done now have adjustments, so a re-run skips
-- them and retries the rest. With edited photos included there is no such
-- skip: a re-run applies the preset again to every photo it can reach.
local function presetRerunText(includeEdited)
  if includeEdited then
    return 'Running it again will apply the preset again to every photo, '
      .. 'including the photos already done. That sets the same preset '
      .. 'settings again, so edits made since then to those settings '
      .. 'will be overwritten.'
  end
  return 'Running it again will skip the photos already done (they now '
    .. 'have adjustments) and try the remaining photos again.'
end

local function applyPresetPackage(context, catalog, folders, package, checkOnly)
  local presetInfo, second = presetFromPackage(package.data)
  if not presetInfo then
    failPackage(package, folders, second)
    return
  end
  local includeEdited = second == true

  local preset, notFoundReason, notFoundDetail = findDevelopPreset(presetInfo)
  if not preset and notFoundReason == 'unreadable' then
    LrDialogs.message('Conrod Bridge', table.concat({
      'Lightroom\'s presets could not be read, so nothing was changed.',
      '',
      string.format('Reading the presets failed: %s',
        tostring(notFoundDetail)),
      '',
      'The package is still in:',
      folders['out'],
    }, '\n'), 'warning')
    return
  end
  if not preset then
    local label = string.format('%q in group %q', presetInfo.name,
      presetInfo.group or DEFAULT_PRESET_GROUP)
    local heading
    if notFoundReason == 'ambiguous' then
      heading = string.format(
        'More than one preset in Lightroom Classic matches %s.', label)
    else
      heading = string.format(
        'Conrod could not find the preset %s in Lightroom Classic.', label)
    end
    LrDialogs.message('Conrod Bridge', table.concat({
      heading,
      '',
      'Nothing was changed.',
      '',
      'Restart Lightroom Classic, or import the preset file in Lightroom '
        .. 'Classic, then run this package again:',
      '',
      presetInfo.file or '(the package does not name a preset file)',
      '',
      'The package is still in:',
      folders['out'],
    }, '\n'), 'warning')
    return
  end

  local progress = startProgress(context, 'Conrod preset')
  progress:setCaption('Reading catalog paths')
  progress:setIndeterminate()
  local byPath, videoByPath = buildPhotoMap(catalog, progress, true)
  local canceled = progress:isCanceled()
  progress:done()
  if canceled then
    return
  end

  local edited = nil
  if not includeEdited then
    local problem
    edited, problem = editedPhotos(catalog)
    if not edited then
      LrDialogs.message('Conrod Bridge', table.concat({
        'Conrod could not tell which photos already have adjustments, '
          .. 'so nothing was changed.',
        '',
        string.format('The search for edited photos failed: %s',
          tostring(problem)),
        '',
        'The package is still in:',
        folders['out'],
      }, '\n'), 'warning')
      return
    end
  end

  local toApply, editedSkipped, missing, invalid =
    classifyPresetEntries(package.data.photos, byPath, videoByPath, edited)

  local summary = presetPreflightText(package, presetInfo, includeEdited,
    toApply, editedSkipped, missing, invalid)
  local details =
    presetDetailText(toApply, editedSkipped, missing, invalid)

  if checkOnly then
    LrDialogs.message('Conrod Bridge',
      table.concat({
        'Check only: nothing was changed.',
        '',
        summary,
        details,
      }, '\n'),
      'info')
    return
  end

  if #toApply == 0 then
    LrDialogs.message('Conrod Bridge',
      table.concat({
        'Nothing to apply.',
        '',
        summary,
        details,
        '',
        'The package was left in:',
        folders['out'],
      }, '\n'),
      'warning')
    return
  end

  if LrDialogs.confirm('Conrod Bridge',
      summary .. '\n\nThe preset is applied in chunks of ' .. CHUNK_SIZE
        .. ' photos at a time, then moved to the done folder.',
      'Apply', 'Cancel') ~= 'ok' then
    return
  end

  local presetName = presetInfo.name
  local okPresetName, presetObjectName =
    taskPcall(function() return preset:getName() end)
  if okPresetName and type(presetObjectName) == 'string'
    and presetObjectName ~= '' then
    presetName = presetObjectName
  end

  local applyProgress = startProgress(context, 'Applying Conrod preset')
  applyProgress:setPortionComplete(0, #toApply)
  local result =
    applyPresetMatched(catalog, toApply, preset, presetName, applyProgress)
  applyProgress:done()

  local lines = {
    string.format('Applied %s.', plural(result.applied, 'photo')),
  }
  if result.failed > 0 then
    lines[1] = string.format('Applied %s, %d failed.',
      plural(result.applied, 'photo'), result.failed)
  end
  local notAttempted = #toApply - result.applied - result.failed
  if notAttempted > 0 then
    lines[#lines + 1] =
      string.format('Not attempted: %s.', plural(notAttempted, 'photo'))
  end
  if result.retriedSingly then
    lines[#lines + 1] = 'Lightroom refused a photo and undid its batch, so the '
      .. 'batch was tried again one photo at a time.'
  end
  if #editedSkipped > 0 then
    lines[#lines + 1] = string.format(
      '%s skipped because of existing adjustments.',
      plural(#editedSkipped, 'photo was', 'photos were'))
  end
  if #missing > 0 then
    lines[#lines + 1] = string.format(
      '%s not in this catalog.', plural(#missing, 'package photo is', 'package photos are'))
  end
  if #invalid > 0 then
    lines[#lines + 1] = string.format(
      '%s skipped (videos or invalid).', plural(#invalid, 'entry was', 'entries were'))
  end
  if #result.problems > 0 then
    lines[#lines + 1] = ''
    lines[#lines + 1] = 'Failed photos:'
    for index = 1, math.min(#result.problems, 8) do
      lines[#lines + 1] = '  ' .. result.problems[index]
    end
    if #result.problems > 8 then
      lines[#lines + 1] =
        string.format('  ... and %d more', #result.problems - 8)
    end
  end

  if result.stopped or result.failed > 0
    or result.applied ~= #toApply then
    lines[#lines + 1] = ''
    if result.stopped then
      lines[#lines + 1] = 'Stopped: ' .. result.stopped
    end
    lines[#lines + 1] = 'The package is still in:'
    lines[#lines + 1] = folders['out']
    lines[#lines + 1] = presetRerunText(includeEdited)
    LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'warning')
    return
  end

  local target, moveProblem = moveToFolder(package, folders, 'done', '.done')
  if target then
    lines[#lines + 1] = ''
    lines[#lines + 1] = 'Moved to:'
    lines[#lines + 1] = target
  else
    lines[#lines + 1] = ''
    lines[#lines + 1] = 'The preset was applied but could not be moved '
      .. 'to the done folder:'
    lines[#lines + 1] = tostring(moveProblem)
  end
  LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'info')
end

local function choosePackage(context, packages)
  local newest = packages[1]
  local ok, choice, checkOnly = taskPcall(function()
    local properties = LrBinding.makePropertyTable(context)
    properties.choice = newest.path
    local factory = LrView.osFactory()
    local items = {}
    for _, package in ipairs(packages) do
      items[#items + 1] = {
        title = packageDescription(package),
        value = package.path,
      }
    end
    local contents = factory:column {
      bind_to_object = properties,
      spacing = factory:control_spacing(),
      factory:static_text {
        title = 'Choose a package from conrod (newest first):',
      },
      factory:popup_menu {
        value = LrView.bind('choice'),
        items = items,
        width = 460,
      },
      factory:static_text {
        title = '"Check only" validates and reports without changing the catalog.',
        font = '<system/small>',
      },
    }
    local answer = LrDialogs.presentModalDialog({
      title = 'Apply verdicts and presets from Conrod',
      contents = contents,
      actionVerb = 'Apply',
      cancelVerb = 'Cancel',
      otherVerb = 'Check only',
    })
    if answer ~= 'ok' and answer ~= 'other' then
      return nil, false
    end
    local selected = nil
    for _, package in ipairs(packages) do
      if package.path == properties.choice then
        selected = package
        break
      end
    end
    return selected or newest, answer == 'other'
  end)

  if not ok or choice == nil then
    -- Either the view could not be built or the user canceled. On a view
    -- failure, offer the newest package instead of failing silently.
    if not ok then
      if LrDialogs.confirm(
          string.format('Use the newest package?\n\n%s', packageDescription(newest)),
          'The package chooser could not be shown.',
          'Use newest', 'Cancel') ~= 'ok' then
        return nil, false
      end
      return newest, false
    end
    return nil, false
  end
  return choice, checkOnly
end

local function preflightText(package, matched, missing, skipped, collectionName)
  local lines = {
    string.format('Package: %s', package.name),
    string.format('Album:   %s', package.label or '(no album label)'),
    string.format('Age:     %s', packageAge(package)),
    '',
    string.format('Matched:               %d', #matched),
    string.format('Not in this catalog:   %d', #missing),
    string.format('Skipped (no verdict):  %d', #skipped),
  }
  if collectionName then
    lines[#lines + 1] = ''
    lines[#lines + 1] = string.format('Collection: %s (picked photos only)', collectionName)
  end
  return table.concat(lines, '\n')
end

local function detailText(matched, missing, skipped)
  local lines = {}
  local function addList(title, items, describe, limit)
    if #items == 0 then
      return
    end
    lines[#lines + 1] = ''
    lines[#lines + 1] = title
    for index = 1, math.min(#items, limit or 10) do
      lines[#lines + 1] = '  ' .. describe(items[index])
    end
    if #items > (limit or 10) then
      lines[#lines + 1] = string.format('  ... and %d more', #items - (limit or 10))
    end
  end
  addList('Matched:', matched, function(item)
    return LrPathUtils.leafName(item.path)
  end)
  addList('Not in this catalog:', missing, function(item)
    return item.path
  end, 5)
  addList('Skipped:', skipped, function(item)
    local name = item.path and LrPathUtils.leafName(item.path) or '?'
    return string.format('%s (%s)', name, item.reason or 'no verdict')
  end, 5)
  return table.concat(lines, '\n')
end

local function applyPackages(context)
  local catalog = LrApplication.activeCatalog()
  local folders = bridgeFolders(bridgeRoot())

  if not isDirectory(folders['out']) then
    LrDialogs.message('Conrod Bridge',
      string.format('No packages yet.\n\nThe bridge folder is:\n%s', folders['out']),
      'info')
    return
  end

  local packages = listPackages(folders)
  if #packages == 0 then
    LrDialogs.message('Conrod Bridge',
      string.format('No pending packages in\n%s', folders['out']),
      'info')
    return
  end

  local package, checkOnly = choosePackage(context, packages)
  if not package then
    return
  end

  if type(package.data) ~= 'table' then
    failPackage(package, folders, package.error or 'the package could not be read')
    return
  end

  local valid, kindOrReason = validatePackage(package.data)
  if not valid then
    failPackage(package, folders, kindOrReason)
    return
  end

  if kindOrReason == 'preset' then
    applyPresetPackage(context, catalog, folders, package, checkOnly)
    return
  end

  local collectionName = packageCollection(package.data)

  local progress = startProgress(context, 'Conrod verdicts')
  progress:setCaption('Reading catalog paths')
  progress:setIndeterminate()
  local byPath = buildPhotoMap(catalog, progress)
  local canceled = progress:isCanceled()
  progress:done()
  if canceled then
    return
  end

  local matched, missing, skipped =
    classifyEntries(package.data.photos, byPath)

  local summary = preflightText(package, matched, missing, skipped, collectionName)
  local details = detailText(matched, missing, skipped)

  if checkOnly then
    LrDialogs.message('Conrod Bridge',
      table.concat({
        'Check only: nothing was changed.',
        '',
        summary,
        details,
      }, '\n'),
      'info')
    return
  end

  if #matched == 0 then
    LrDialogs.message('Conrod Bridge',
      table.concat({
        'Nothing to apply.',
        '',
        summary,
        details,
        '',
        'The package was left in:',
        folders['out'],
      }, '\n'),
      'warning')
    return
  end

  if LrDialogs.confirm('Conrod Bridge',
      summary .. '\n\nThe package is applied in chunks of ' .. CHUNK_SIZE
        .. ' photos at a time, then moved to the done folder.',
      'Apply', 'Cancel') ~= 'ok' then
    return
  end

  local applyProgress = startProgress(context, 'Applying Conrod verdicts')
  applyProgress:setPortionComplete(0, #matched)
  local overwrite = package.data.overwrite
  if type(overwrite) ~= 'table' then
    overwrite = {}
  end
  local result = applyMatched(catalog, matched, collectionName, applyProgress, {
    rating = overwrite.rating == true,
    label = overwrite.label == true,
    pick = overwrite.pick == true,
  })
  applyProgress:done()

  local lines = {
    string.format('Applied %s.', plural(result.applied, 'photo')),
  }
  if result.failed > 0 then
    lines[1] = string.format('Applied %s, %d failed.', plural(result.applied, 'photo'), result.failed)
  end
  if collectionName then
    if result.addedToCollection > 0 then
      lines[#lines + 1] = string.format('Added %s to "%s".',
        plural(result.addedToCollection, 'picked photo'), collectionName)
    elseif result.collectionError then
      lines[#lines + 1] = result.collectionError
    end
  end
  if result.retriedSingly then
    lines[#lines + 1] = 'Lightroom refused a photo and undid its batch, so the '
      .. 'batch was tried again one photo at a time.'
  end
  if #missing > 0 then
    lines[#lines + 1] = string.format('%s not in this catalog.', plural(#missing, 'package photo is', 'package photos are'))
  end
  if #skipped > 0 then
    lines[#lines + 1] = string.format('%s skipped (no verdict or invalid).', plural(#skipped, 'entry was', 'entries were'))
  end
  if #result.problems > 0 then
    lines[#lines + 1] = ''
    lines[#lines + 1] = 'Failed photos:'
    for index = 1, math.min(#result.problems, 8) do
      lines[#lines + 1] = '  ' .. result.problems[index]
    end
    if #result.problems > 8 then
      lines[#lines + 1] = string.format('  ... and %d more', #result.problems - 8)
    end
  end

  if result.stopped then
    lines[#lines + 1] = ''
    lines[#lines + 1] = 'Stopped: ' .. result.stopped
    lines[#lines + 1] = 'The package is still in:'
    lines[#lines + 1] = folders['out']
    lines[#lines + 1] = 'Re-running it is safe: already-applied photos are idempotent.'
    LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'warning')
    return
  end

  if result.applied ~= #matched then
    lines[#lines + 1] = ''
    lines[#lines + 1] = string.format(
      'Applied %d of %s, so the package was not moved to done.',
      result.applied, plural(#matched, 'matched photo'))
    lines[#lines + 1] = 'The package is still in:'
    lines[#lines + 1] = folders['out']
    lines[#lines + 1] = 'Re-running it is safe: already-applied photos are idempotent.'
    LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'warning')
    return
  end

  local target, moveProblem = moveToFolder(package, folders, 'done', '.done')
  if target then
    lines[#lines + 1] = ''
    lines[#lines + 1] = 'Moved to:'
    lines[#lines + 1] = target
  else
    lines[#lines + 1] = ''
    lines[#lines + 1] = 'The package was applied but could not be moved to the done folder:'
    lines[#lines + 1] = tostring(moveProblem)
  end
  LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'info')
end

--- Pending packages ---------------------------------------------------------

local function showPending(context)
  local catalog = LrApplication.activeCatalog()
  local folders = bridgeFolders(bridgeRoot())
  local lines = {}

  if not ensureDirectory(folders['out']) then
    LrDialogs.message('Conrod Bridge',
      string.format('Cannot create the bridge folder:\n%s', folders['out']),
      'critical')
    return
  end

  local packages = listPackages(folders)

  if #packages == 0 then
    lines[#lines + 1] = 'No pending packages.'
  else
    lines[#lines + 1] = string.format('%s pending:', plural(#packages, 'package'))
    lines[#lines + 1] = ''
    for index, package in ipairs(packages) do
      lines[#lines + 1] = string.format('%d. %s', index, packageDescription(package))
      lines[#lines + 1] = '   ' .. LrPathUtils.leafName(package.path)
    end
  end
  lines[#lines + 1] = ''
  lines[#lines + 1] = 'Folder:'
  lines[#lines + 1] = folders['out']

  LrDialogs.message('Conrod Bridge', table.concat(lines, '\n'), 'info')
  taskPcall(function() LrShell.revealInShell(folders['out']) end)
end

--- Menu entry points --------------------------------------------------------

local function runAsync(name, action)
  LrTasks.startAsyncTask(function()
    LrFunctionContext.callWithContext(name, function(context)
      local ok, problem = taskPcall(action, context)
      if not ok then
        LrDialogs.message('Conrod Bridge',
          string.format('%s failed:\n\n%s', name, tostring(problem)),
          'critical')
      end
    end)
  end, name)
end

function Bridge.sendFlags()
  runAsync('Send flags to Conrod', sendFlags)
end

function Bridge.applyPackages()
  runAsync('Apply a package from Conrod', applyPackages)
end

-- Kept so older menu files that call the verdicts name keep working.
Bridge.applyVerdicts = Bridge.applyPackages

function Bridge.showPending()
  runAsync('Show pending packages', showPending)
end

return Bridge
