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

Write.BATCH = 50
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

-- Applies items in batches of Write.BATCH. block(items) runs one write block
-- and returns its status and cause. Returns
--   { applied = { items }, failed = { { item, cause } }, retried = bool,
--     stopped = nil | 'cancelled' | 'busy', cause = text }
-- Items after a stop are neither applied nor failed: they were not tried.
function Write.run(items, block, progress, onRefused)
  local result = { applied = {}, failed = {}, retried = false }
  local total = #items
  local index = 1
  while index <= total do
    if progress and progress:isCanceled() then
      result.stopped = 'cancelled'
      return result
    end
    local last = math.min(index + Write.BATCH - 1, total)
    local chunk = {}
    for position = index, last do
      chunk[#chunk + 1] = items[position]
    end
    local status, cause = block(chunk)
    if status == 'executed' then
      for _, item in ipairs(chunk) do
        result.applied[#result.applied + 1] = item
      end
    elseif status == 'busy' then
      result.stopped = 'busy'
      result.cause = cause
      return result
    else
      result.retried = true
      if onRefused then
        onRefused()
      end
      for _, item in ipairs(chunk) do
        local single, singleCause = block({ item })
        if single == 'executed' then
          result.applied[#result.applied + 1] = item
        elseif single == 'busy' then
          result.stopped = 'busy'
          result.cause = singleCause
          return result
        else
          result.failed[#result.failed + 1] = { item = item, cause = singleCause }
        end
      end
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
