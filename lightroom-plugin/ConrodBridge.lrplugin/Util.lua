-- Util.lua -- small helpers shared by the other modules.

local LrTasks = import 'LrTasks'

local Util = {}

-- Lua's pcall() detaches the call from Lightroom's cooperative tasking, so
-- anything that may yield (dialogs, write blocks, creating keywords and
-- collections) fails inside it ("attempt to yield across metamethod/C-call
-- boundary"). Every protected call in this plug-in goes through
-- LrTasks.pcall(), inside a write block most of all.
function Util.pcall(func, ...)
  if type(LrTasks.pcall) == 'function' then
    return LrTasks.pcall(func, ...)
  end
  return pcall(func, ...)
end

function Util.trim(text)
  return (text:gsub('^%s+', ''):gsub('%s+$', ''))
end

-- Absolute paths from Windows, compared case-insensitively with one
-- separator and no trailing separator.
function Util.pathKey(path)
  if type(path) ~= 'string' then
    return nil
  end
  local key = path:gsub('/', '\\')
  key = key:gsub('%s+$', '')
  if #key > 3 then
    key = key:gsub('\\+$', '')
  end
  return key:lower()
end

-- True when child is parent or sits somewhere below it.
function Util.isInside(child, parent)
  local childKey, parentKey = Util.pathKey(child), Util.pathKey(parent)
  if not childKey or not parentKey then
    return false
  end
  if childKey == parentKey then
    return true
  end
  local prefix = parentKey
  if prefix:sub(-1) ~= '\\' then
    prefix = prefix .. '\\'
  end
  return childKey:sub(1, #prefix) == prefix
end

-- A folder on a share can have several spellings: its own, and one for every
-- drive letter that stands for the share. `roots` is the list of them (Conrod
-- writes it: the album's root, then the album's `aliases`); a path inside any
-- of them is inside the folder.

-- 'same' when path is one of roots, 'inside' when below one, else nil; with
-- the length of the matching root's key, so the closest one can be told.
function Util.matchRoot(path, roots)
  local best, bestLength
  for _, root in ipairs(roots or {}) do
    local length = Util.pathKey(root) and #Util.pathKey(root)
    if Util.isInside(path, root) then
      local kind = Util.pathKey(path) == Util.pathKey(root) and 'same' or 'inside'
      if not best or kind == 'same' or length > bestLength then
        best, bestLength = kind, length
      end
      if kind == 'same' then
        break
      end
    end
  end
  return best, bestLength
end

-- The keys of path under every spelling of its folder: its own key first.
-- A photo Lightroom knows as Z:\shoot\a.CR3 is found by \\nas\share\shoot\a.CR3.
function Util.keys(path, roots)
  local key = Util.pathKey(path)
  local keys = { key }
  if not key or type(roots) ~= 'table' then
    return keys
  end
  local function base(root)
    local rootKey = Util.pathKey(root)
    return rootKey and (rootKey:gsub('\\+$', ''))
  end
  for _, root in ipairs(roots) do
    local from = base(root)
    if from and Util.isInside(path, root) then
      local rest = key:sub(#from + 1)
      for _, other in ipairs(roots) do
        local to = base(other)
        if to and to ~= from then
          local candidate = to .. rest
          if candidate:match('^%a:$') then
            candidate = candidate .. '\\'
          end
          keys[#keys + 1] = candidate
        end
      end
      break
    end
  end
  return keys
end

-- map[...] for the path under any of its spellings: the value and the key
-- that found it.
function Util.lookup(map, path, roots)
  for _, key in ipairs(Util.keys(path, roots)) do
    if map[key] ~= nil then
      return map[key], key
    end
  end
  return nil
end

function Util.filePart(text)
  local name = tostring(text or ''):gsub('[^%w%-%._ ]', '-')
  name = name:gsub('%s+', '-')
  name = name:gsub('%-+', '-')
  name = name:gsub('^%-+', ''):gsub('%-+$', '')
  if name == '' then
    name = 'folder'
  end
  if #name > 60 then
    name = name:sub(1, 60)
  end
  return name
end

function Util.leafName(path)
  local cleaned = tostring(path or ''):gsub('[/\\]+$', '')
  return cleaned:match('[^/\\]+$') or cleaned
end

function Util.parentOf(path)
  if type(path) ~= 'string' then
    return nil
  end
  return path:match('^(.*)[/\\][^/\\]+$')
end

-- Waits. LrTasks.sleep is in every SDK this plug-in supports, but if it were
-- missing the task still gives way to Lightroom instead of spinning.
function Util.sleep(seconds)
  if type(LrTasks.sleep) == 'function' then
    LrTasks.sleep(seconds)
    return
  end
  local until_ = Util.clock() + seconds
  repeat
    LrTasks.yield()
  until Util.clock() >= until_
end

-- Seconds on a clock that only has to be steady, for waiting and for
-- spacing refreshes. Lightroom's own clock when it exists.
function Util.clock()
  local ok, LrDate = pcall(import, 'LrDate')
  if ok and type(LrDate) == 'table' and type(LrDate.currentTime) == 'function' then
    return LrDate.currentTime()
  end
  return os.time()
end

return Util
