-- Requests.lua -- what this plug-in writes for Conrod, into in\.
--
-- Each request is one small file, written whole and then put in place, so
-- Conrod never reads half a file. Conrod reads them when it is running, or
-- the next time it starts.

local use = ...
local Json = use 'Json'
local Paths = use 'Paths'
local Util = use 'Util'

local Requests = {}

local FORMAT = 'conrod.lightroom.bridge'
local PLUGIN_VERSION = '2.0.0'
Requests.PLUGIN_VERSION = PLUGIN_VERSION

local function envelope(version, kind)
  return {
    format = FORMAT,
    version = version,
    direction = 'to-conrod',
    kind = kind,
    created_at = Paths.nowIso(),
    producer = { app = 'conrod-bridge', version = PLUGIN_VERSION },
  }
end

-- Writes data under in\ as <prefix>-<time>.json. Returns true, or nil plus
-- the technical cause.
local function write(prefix, name, data)
  local folders, problem = Paths.folders()
  if not folders then
    return nil, problem
  end
  if not Paths.ensureDirectory(folders['in']) then
    return nil, 'cannot create ' .. folders['in']
  end
  Paths.cleanStaleWrites(folders['in'])
  local fileName = string.format('%s-%s-%d.json', prefix, Util.filePart(name), os.time())
  local path, writeProblem = Paths.writeTextAtomic(folders['in'], fileName, Json.encode(data))
  if not path then
    return nil, writeProblem
  end
  return path
end

local function markOf(entry)
  return {
    path = entry.path,
    rating = entry.rating or Json.null,
    pick = entry.pick or Json.null,
    label = entry.label or Json.null,
  }
end

local function markList(entries)
  local photos = Json.array()
  for index, entry in ipairs(entries) do
    photos[index] = markOf(entry)
  end
  return photos
end

-- Ask Conrod to open its import window for a folder, a collection or a
-- selection. source = { type, name }; folders = { { path, recursive } };
-- entries = the photos with the marks already set in Lightroom.
function Requests.import(source, folderList, entries)
  local data = envelope(2, 'import')
  data.source = { type = source.type, name = source.name }
  local folders = Json.array()
  for index, folder in ipairs(folderList) do
    folders[index] = { path = folder.path, recursive = folder.recursive and true or false }
  end
  data.folders = folders
  data.photos = markList(entries)
  return write('import', source.name, data)
end

-- Ask Conrod to show a photo or a folder.
function Requests.open(path)
  local data = envelope(2, 'open')
  data.path = path
  return write('open', Util.leafName(path), data)
end

-- Ask Conrod to write the finished album's results now. Two albums can have
-- the same folder, so the album's number goes along: Conrod answers for that
-- album, and one that is gone is answered by its folder.
function Requests.results(path, albumId)
  local data = envelope(2, 'results')
  data.path = path
  local name = Util.leafName(path)
  if type(albumId) == 'number' then
    data.job_id = albumId
    name = name .. '-' .. string.format('%d', albumId)
  end
  return write('results', name, data)
end

-- The stars and flags of these photos, as they are in Lightroom (the
-- oldest request Conrod understands).
function Requests.marks(label, root, entries)
  local data = envelope(1, nil)
  data.album = { label = label, root = (root and root ~= '') and root or nil }
  data.photos = markList(entries)
  return write('flags', label, data)
end

return Requests
