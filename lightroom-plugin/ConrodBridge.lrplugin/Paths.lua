-- Paths.lua -- where the shared folder is, and reading and writing files in it.
--
-- Lightroom has no os.getenv, so the home folder comes from
-- LrPathUtils.getStandardFilePath('home'). The shared folder is
-- <home>/.conrod/bridge with these parts:
--   in\      requests from this plug-in, read by Conrod
--   out\     results and presets written by Conrod, read here
--   done\    what was used, failed\ what could not be used
--   status\albums.json   what Conrod says about its albums
--   app.json             where Conrod is and which version

local use = ...
local LrFileUtils = import 'LrFileUtils'
local LrPathUtils = import 'LrPathUtils'
local Util = use 'Util'
local Text = use 'Text'

local Paths = {}

-- Lightroom dates are seconds since 2001-01-01T00:00:00Z.
local LR_EPOCH_OFFSET = 978307200

local safe = Util.pcall

function Paths.home()
  local ok, value = safe(function() return LrPathUtils.getStandardFilePath('home') end)
  if ok and type(value) == 'string' and value ~= '' then
    return value
  end
  return nil
end

-- Returns the shared folder, or nil plus the sentence to show.
function Paths.root()
  local home = Paths.home()
  if not home then
    return nil, Text.app.noHome
  end
  return LrPathUtils.child(LrPathUtils.child(home, '.conrod'), 'bridge')
end

function Paths.folders()
  local root, problem = Paths.root()
  if not root then
    return nil, problem
  end
  return {
    root = root,
    ['in'] = LrPathUtils.child(root, 'in'),
    out = LrPathUtils.child(root, 'out'),
    done = LrPathUtils.child(root, 'done'),
    failed = LrPathUtils.child(root, 'failed'),
    status = LrPathUtils.child(root, 'status'),
    statusFile = LrPathUtils.child(LrPathUtils.child(root, 'status'), 'albums.json'),
    appFile = LrPathUtils.child(root, 'app.json'),
  }
end

function Paths.kind(path)
  local ok, kind = safe(function() return LrFileUtils.exists(path) end)
  if ok then
    return kind
  end
  return false
end

function Paths.isDirectory(path)
  return Paths.kind(path) == 'directory'
end

function Paths.isFile(path)
  return Paths.kind(path) == 'file'
end

function Paths.exists(path)
  return Paths.kind(path) ~= false
end

function Paths.ensureDirectory(path)
  if Paths.isDirectory(path) then
    return true
  end
  safe(function() LrFileUtils.createAllDirectories(path) end)
  if Paths.isDirectory(path) then
    return true
  end
  safe(function() LrFileUtils.createDirectory(path) end)
  return Paths.isDirectory(path)
end

-- Deletes a file that is still there. Returns true when it was.
function Paths.removeFile(path)
  if type(path) ~= 'string' or not Paths.isFile(path) then
    return false
  end
  local ok, removed = safe(function() return LrFileUtils.delete(path) end)
  return ok and removed ~= false and not Paths.exists(path)
end

function Paths.readText(path)
  local ok, contents = safe(function() return LrFileUtils.readFile(path) end)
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
-- A file is published only after the complete file has been closed.
function Paths.writeTextAtomic(directory, name, text)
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
  local temporaryPath = LrPathUtils.child(staging, 'file.tmp')
  local function clean()
    safe(function() LrFileUtils.delete(staging) end)
  end
  local handle, openError = io.open(temporaryPath, 'wb')
  if not handle then
    clean()
    return nil, string.format('cannot write %s (%s)', temporaryPath, tostring(openError))
  end
  local wrote, writeError = safe(function()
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
    local called, moved, moveError = safe(LrFileUtils.move, temporaryPath, finalPath)
    if called and moved then
      clean()
      return finalPath
    end
    failure = moveError or moved
    if not Paths.exists(finalPath) then
      break
    end
  end
  clean()
  return nil, string.format('rename failed (%s)', tostring(failure))
end

-- Lists a directory without ever breaking out of the LrFileUtils iterator
-- (the SDK requires the loop to run to completion).
function Paths.list(directory)
  local entries = {}
  if not Paths.isDirectory(directory) then
    return entries
  end
  safe(function()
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

-- Normal failures clean their own files. Reap staging folders left by a crash
-- on a later write, without touching published files.
function Paths.cleanStaleWrites(directory)
  local cutoff = os.time() - 86400
  for _, path in ipairs(Paths.list(directory)) do
    local leaf = LrPathUtils.leafName(path)
    local stamp = tonumber(leaf:match('^%.conrod%-write%-(%d+)%-%d+$'))
    if stamp and stamp < cutoff and Paths.isDirectory(path) then
      local part = LrPathUtils.child(path, 'file.tmp')
      safe(function()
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

function Paths.modifiedUnix(path)
  local ok, attributes = safe(function() return LrFileUtils.fileAttributes(path) end)
  if ok and type(attributes) == 'table'
    and type(attributes.fileModificationDate) == 'number' then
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

function Paths.isoToUnix(text)
  if type(text) ~= 'string' then
    return nil
  end
  local y, month, day, hour, minute, second =
    text:match('^(%d%d%d%d)%-(%d%d)%-(%d%d)T(%d%d):(%d%d):(%d%d)')
  if not y then
    return nil
  end
  local asLocal = os.time({
    year = tonumber(y),
    month = tonumber(month),
    day = tonumber(day),
    hour = tonumber(hour),
    min = tonumber(minute),
    sec = tonumber(second),
    isdst = false,
  })
  if not asLocal then
    return nil
  end
  return asLocal + utcOffsetSeconds()
end

function Paths.nowIso()
  return os.date('!%Y-%m-%dT%H:%M:%SZ')
end

-- Moves a file out of the way, into done\ or failed\, under a name that
-- cannot clash. Returns true, or nil plus the technical cause.
function Paths.moveAside(folders, folderName, path, suffix)
  local directory = folders[folderName]
  if not Paths.ensureDirectory(directory) then
    return nil, 'cannot create ' .. directory
  end
  local base = LrPathUtils.leafName(path):gsub('%.[jJ][sS][oO][nN]$', '')
  local stamp = os.time()
  local target = LrPathUtils.child(directory, string.format('%s.%d%s', base, stamp, suffix))
  local counter = 1
  while Paths.exists(target) do
    counter = counter + 1
    target = LrPathUtils.child(directory,
      string.format('%s.%d-%d%s', base, stamp, counter, suffix))
  end
  local ok, moved, problem = safe(function() return LrFileUtils.move(path, target) end)
  if ok and moved ~= false and Paths.exists(target) then
    return target
  end
  return nil, tostring(problem or moved or 'the file could not be moved')
end

return Paths
