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
