-- Write.lua -- changing the Lightroom catalog, a batch at a time.
--
-- Facts about Lightroom that shape this file (all proven in Lightroom
-- Classic 16.0.1):
--   * A value Lightroom refuses (rating 0, label nil, ...) is reported only
--     when the write block ENDS. No pcall inside the block can catch it, the
--     error names no photo, and everything the block did is undone.
--   * So values are checked before a block starts (valueProblem), and a block
--     that still ends that way is tried again one photo at a time: the photos
--     Lightroom accepts are applied, the one it refuses is left alone and
--     counted. Nothing is lost silently.
--   * A plain pcall inside a block breaks creating keywords and collections.
--     Everything here uses LrTasks.pcall.
--   * A block that never ran (Lightroom was busy) changes nothing.

local use = ...
local LrTasks = import 'LrTasks'
local Catalog = use 'Catalog'
local Util = use 'Util'

local Write = {}

Write.BATCH = 500
Write.TIMEOUT = 60
-- How many write blocks Lightroom has kept since the last reset; the runner
-- uses it to say whether anything changed when something unexpected happens.
Write.executed = 0

-- Runs one catalog:withWriteAccessDo block. Since SDK 4.0 the call returns
-- "executed", "queued" or "aborted" and does not throw when write access is
-- not obtained within the timeout: an aborted block never ran its function.
-- A nil status is the pre-4.0 result and is accepted only when the body
-- really ran. Returns:
--   'executed'  the block ran to the end and Lightroom kept its changes
--   'busy'      the block never ran; nothing was changed
--   'refused'   the block ran and Lightroom ended it, which undoes the whole
--               block
-- The second result is the technical cause.
function Write.block(catalog, name, body)
  local ran = false
  local ok, status = Util.pcall(function()
    return catalog:withWriteAccessDo(name, function()
      ran = true
      body()
    end, { timeout = Write.TIMEOUT })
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
  Write.executed = Write.executed + 1
  return 'executed'
end

-- Lightroom reports a refused value only when the block ends and names no
-- photo, so every value is checked here before any block starts: stars 1 to 5
-- (no stars is cleared with nil, never written as 0), a flag of -1, 0 or 1,
-- one of the five colour names. Returns a reason, or nil when acceptable.
function Write.valueProblem(rating, pick, label)
  if rating ~= nil then
    if type(rating) ~= 'number' or rating % 1 ~= 0 or rating < 1 or rating > 5 then
      return 'rating is not an integer 1-5'
    end
  end
  if pick ~= nil then
    if type(pick) ~= 'number' or (pick ~= -1 and pick ~= 0 and pick ~= 1) then
      return 'pick is not -1, 0 or 1'
    end
  end
  if label ~= nil then
    if type(label) ~= 'string' or not Catalog.COLOURS[label] then
      return 'label is not a colour name'
    end
  end
  return nil
end

-- Lightroom refuses some keyword names, and (like any refused value) only
-- when the block ends, which undoes the photo's stars with it. So a name is
-- checked here before it is used: not empty, no space or line break at either
-- end, none of , ; | (they split or nest keywords). Returns a reason, or nil
-- when acceptable.
function Write.keywordProblem(name)
  if type(name) ~= 'string' or name == '' then
    return 'keyword is empty'
  end
  if name:find('^%s') or name:find('%s$') then
    return 'keyword starts or ends with a space'
  end
  if name:find('[,;|%c]') then
    return 'keyword has a character Lightroom does not accept'
  end
  return nil
end

-- Applies items in blocks of up to Write.BATCH. block(items) runs one write
-- block and returns its status and cause. A block Lightroom refuses is undone
-- as a whole, so it is split in halves until the refused photo is alone: few
-- blocks are used, the photos Lightroom accepts are kept, the refused one is
-- counted as failed. Each block that is kept is one step of Edit > Undo.
-- Returns
--   { applied = { items }, failed = { { item, cause } }, retried = bool,
--     blocks = number of blocks Lightroom kept,
--     stopped = nil | 'cancelled' | 'busy', cause = text }
-- Items after a stop are neither applied nor failed: they were not tried.
-- Cancel is looked at before every block.
function Write.run(items, block, progress, onRefused)
  local result = { applied = {}, failed = {}, retried = false, blocks = 0 }
  local total = #items

  local function slice(list, first, last)
    local part = {}
    for position = first, last do
      part[#part + 1] = list[position]
    end
    return part
  end

  -- Returns false when the run has to stop.
  local function settle(chunk)
    if progress and progress:isCanceled() then
      result.stopped = 'cancelled'
      return false
    end
    local status, cause = block(chunk)
    if status == 'executed' then
      result.blocks = result.blocks + 1
      for _, item in ipairs(chunk) do
        result.applied[#result.applied + 1] = item
      end
      return true
    elseif status == 'busy' then
      result.stopped = 'busy'
      result.cause = cause
      return false
    end
    result.retried = true
    if onRefused then
      onRefused()
    end
    if #chunk == 1 then
      result.failed[#result.failed + 1] = { item = chunk[1], cause = cause }
      return true
    end
    local middle = math.floor(#chunk / 2)
    return settle(slice(chunk, 1, middle)) and settle(slice(chunk, middle + 1, #chunk))
  end

  local index = 1
  while index <= total do
    local last = math.min(index + Write.BATCH - 1, total)
    if not settle(slice(items, index, last)) then
      return result
    end
    if progress then
      progress:setPortionComplete(last, total)
    end
    index = last + 1
    LrTasks.yield()
  end
  return result
end

return Write
