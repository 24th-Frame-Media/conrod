-- Results.lua -- bringing Conrod's stars, flags, colours, keywords and
-- collection into Lightroom.
--
-- plan() decides, photo by photo, what would change given the ticks and the
-- marks Lightroom has now; nothing is written. The summary shown before the
-- button is that plan, so what is promised is what is done. apply() writes
-- exactly the plan. Marks set by hand are kept unless "replace" is on, and a
-- colour is never cleared (no value for that is used).

local use = ...
local Catalog = use 'Catalog'
local Json = use 'Json'
local Util = use 'Util'
local Write = use 'Write'

local Results = {}

Results.COLLECTION_SET = 'Conrod'

local safe = Util.pcall

local function nothing(value)
  if value == Json.null then
    return nil
  end
  return value
end

local function keywordsOf(entry)
  local keywords = nothing(entry.keywords)
  if keywords == nil then
    return nil
  end
  if type(keywords) ~= 'table' then
    return nil, 'keywords is not an array'
  end
  local names = {}
  for _, value in ipairs(keywords) do
    if type(value) ~= 'string' then
      return nil, 'keywords contains a non-string'
    end
    local name = Util.trim(value)
    if name ~= '' then
      names[#names + 1] = name
    end
  end
  return names
end

-- One entry of a results file, checked. Returns the entry or nil plus the
-- reason it cannot be used.
local function readEntry(entry)
  if type(entry) ~= 'table' or entry == Json.null then
    return nil, 'entry is not an object'
  end
  if type(entry.path) ~= 'string' or entry.path == '' then
    return nil, 'entry has no path'
  end
  local rating, pick, label = nothing(entry.rating), nothing(entry.pick), nothing(entry.label)
  if rating ~= nil and (type(rating) ~= 'number' or rating % 1 ~= 0
    or rating < 0 or rating > 5) then
    return nil, 'rating is not an integer 0-5'
  end
  if type(label) == 'string' then
    label = label:lower()
  end
  local problem = Write.valueProblem(rating ~= nil and rating > 0 and rating or nil, pick, label)
  if problem then
    return nil, problem
  end
  local keywords, keywordProblem = keywordsOf(entry)
  if keywordProblem then
    return nil, keywordProblem
  end
  return { path = entry.path, rating = rating, pick = pick, label = label,
    keywords = keywords }
end

local function collectionName(data)
  local name = data.collection
  if type(name) ~= 'string' then
    return nil
  end
  name = Util.trim(name)
  if name == '' then
    return nil
  end
  return name
end

-- Adds what one results file says to the plan. A photo belongs to the first
-- file that has an entry for it (claimed): the files come newest album first,
-- so a photo that two albums hold is written once, from the newest.
local function addFile(plan, info, byPath, options, claimed, strangers)
  local name = collectionName(info.data)
  for _, raw in ipairs(info.data.photos) do
    local entry, problem = readEntry(raw)
    if not entry then
      plan.bad = plan.bad + 1
      plan.problems[#plan.problems + 1] = problem
    else
      local row = Util.lookup(byPath, entry.path, info.roots)
      if not row then
        local key = Util.pathKey(entry.path)
        if not (key and strangers[key]) then
          if key then
            strangers[key] = true
          end
          plan.others = plan.others + 1
        end
      elseif claimed[row] ~= nil and claimed[row] ~= info then
        -- another album's file already spoke for this photo
      else
        if claimed[row] == nil then
          plan.matched = plan.matched + 1
        end
        claimed[row] = info
        plan.claimed[row] = true
        local item = { photo = row.photo, path = row.path }
        local kept = false
        local changes = false

        if options.stars and entry.rating ~= nil then
          local has = (row.rating or 0) > 0
          if entry.rating > 0 then
            if options.replace or not has then
              if row.rating ~= entry.rating then
                item.rating = entry.rating
                plan.stars = plan.stars + 1
                changes = true
              end
            elseif row.rating ~= entry.rating then
              kept = true
            end
          elseif options.replace and has then
            item.rating = 'clear'
            plan.starsRemoved = plan.starsRemoved + 1
            changes = true
          end
        end

        if options.flags and entry.pick ~= nil then
          local current = row.pick or 0
          if options.replace then
            if current ~= entry.pick then
              item.pick = entry.pick
              changes = true
            end
          elseif entry.pick ~= 0 then
            if current == 0 then
              item.pick = entry.pick
              changes = true
            elseif current ~= entry.pick then
              kept = true
            end
          end
          if item.pick == 1 then
            plan.picks = plan.picks + 1
          elseif item.pick == -1 then
            plan.rejects = plan.rejects + 1
          elseif item.pick == 0 then
            plan.unflagged = plan.unflagged + 1
          end
        end

        if options.colours and entry.label ~= nil then
          local has = Catalog.hasColour(row.colourRaw)
          if options.replace or not has then
            if row.label ~= entry.label then
              item.label = entry.label
              plan.colours = plan.colours + 1
              changes = true
            end
          elseif row.label ~= entry.label then
            kept = true
          end
        end

        if options.keywords and entry.keywords and #entry.keywords > 0 then
          -- Names Lightroom would refuse are left out here: the photo keeps
          -- its stars, flags and colour, and the refusal is counted.
          local accepted, refused = {}, {}
          for _, name in ipairs(entry.keywords) do
            if Write.keywordProblem(name) then
              refused[#refused + 1] = name
            else
              accepted[#accepted + 1] = name
            end
          end
          if #refused > 0 then
            item.keywordsRefused = refused
          end
          if #accepted > 0 then
            item.keywords = accepted
            plan.keywordPhotos = plan.keywordPhotos + 1
            changes = true
          end
        end

        if options.collection and name and entry.pick == 1 then
          item.collect = name
          plan.collectionAdds = plan.collectionAdds + 1
          changes = true
          if not plan.collectionSeen[name] then
            plan.collectionSeen[name] = true
            plan.collectionNames[#plan.collectionNames + 1] = name
          end
        end

        if kept then
          plan.kept = plan.kept + 1
        end
        if changes then
          plan.items[#plan.items + 1] = item
          plan.keywordsRefused = plan.keywordsRefused + #(item.keywordsRefused or {})
        end
      end
    end
  end
end

-- options = { stars, flags, colours, keywords, collection, replace }
-- byPath = Catalog.byPath(rows) for the photos in view.
-- infos = the results files to use, newest album first.
function Results.planAll(infos, byPath, options)
  local plan = {
    picks = 0, rejects = 0, unflagged = 0, stars = 0, starsRemoved = 0,
    colours = 0, keywordPhotos = 0, keywordsRefused = 0, collectionAdds = 0,
    kept = 0, others = 0, bad = 0, matched = 0,
    collectionName = infos[1] and collectionName(infos[1].data) or nil,
    collectionNames = {}, collectionSeen = {},
    claimed = {},
    items = {}, problems = {},
  }
  local claimed, strangers = {}, {}
  for _, info in ipairs(infos) do
    addFile(plan, info, byPath, options, claimed, strangers)
  end
  return plan
end

-- One file: the plan of Results.planAll for it alone.
function Results.plan(info, byPath, options)
  return Results.planAll({ info }, byPath, options)
end

--- Writing -------------------------------------------------------------------------------------

local function isRealCollection(candidate)
  if type(candidate) ~= 'table' then
    return false
  end
  if type(candidate.isSmartCollection) == 'function' then
    local ok, smart = safe(function() return candidate:isSmartCollection() end)
    if not ok or smart then
      return false
    end
  end
  return true
end

local function findOrCreateCollectionSet(catalog)
  local ok, sets = safe(function() return catalog:getChildCollectionSets() end)
  if ok and type(sets) == 'table' then
    for _, candidate in ipairs(sets) do
      local okName, name = safe(function() return candidate:getName() end)
      if okName and name == Results.COLLECTION_SET and isRealCollection(candidate)
        and type(candidate.getChildCollections) == 'function' then
        return candidate
      end
    end
  end
  local created, result = safe(function()
    return catalog:createCollectionSet(Results.COLLECTION_SET, nil, true)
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
  local ok, children = safe(function() return set:getChildCollections() end)
  if ok and type(children) == 'table' then
    for _, candidate in ipairs(children) do
      local okName, childName = safe(function() return candidate:getName() end)
      if okName and childName == name and isRealCollection(candidate) then
        return candidate
      end
    end
  end
  local created, result = safe(function()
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
  local ok, keyword = safe(function()
    return catalog:createKeyword(name, {}, true, nil, true)
  end)
  if ok and keyword then
    cache[name] = keyword
    return keyword
  end
  return nil
end

-- Writes one photo's marks. Only what the plan decided: "no stars" is nil
-- (0 is refused), a flag is -1, 0 or 1, a colour is one of the five names.
local function writeItem(catalog, item, keywordCache)
  local photo = item.photo
  if item.rating == 'clear' then
    photo:setRawMetadata('rating', nil)
  elseif item.rating ~= nil then
    photo:setRawMetadata('rating', item.rating)
  end
  if item.pick ~= nil then
    photo:setRawMetadata('pickStatus', item.pick)
  end
  if item.label ~= nil then
    photo:setRawMetadata('colorNameForLabel', item.label)
  end
  for _, name in ipairs(item.keywords or {}) do
    local keyword = keywordFor(catalog, name, keywordCache)
    if keyword then
      photo:addKeyword(keyword)
    end
  end
end

-- Applies a plan. Returns Write.run's result plus counts of what was done
-- and collectionProblem when the collection could not be made.
function Results.apply(catalog, plan, progress)
  local keywordCache = {}
  local collectionProblem = nil
  local sendable, rejected = {}, {}
  for _, item in ipairs(plan.items) do
    local rating = item.rating
    if rating == 'clear' then
      rating = nil
    end
    local problem = Write.valueProblem(rating, item.pick, item.label)
    if problem then
      rejected[#rejected + 1] = { item = item, cause = problem }
    else
      sendable[#sendable + 1] = item
    end
  end

  local function block(items)
    local added = false
    local status, cause = Write.block(catalog, 'Conrod results', function()
      added = false
      for _, item in ipairs(items) do
        writeItem(catalog, item, keywordCache)
      end
      -- Each album keeps its own collection: the photos are grouped by the
      -- name their file gave.
      local order, groups = {}, {}
      for _, item in ipairs(items) do
        if item.collect then
          if not groups[item.collect] then
            groups[item.collect] = {}
            order[#order + 1] = item.collect
          end
          local group = groups[item.collect]
          group[#group + 1] = item.photo
        end
      end
      local problem
      for _, name in ipairs(order) do
        local collection = findOrCreateCollection(catalog, name)
        if collection then
          collection:addPhotos(groups[name])
        else
          problem = 'could not make the collection ' .. name
        end
      end
      if #order > 0 then
        collectionProblem = problem
      end
    end)
    return status, cause
  end

  local result = Write.run(sendable, block, progress, function()
    -- Keywords made in a block Lightroom undid no longer exist.
    for name in pairs(keywordCache) do
      keywordCache[name] = nil
    end
  end)
  for _, entry in ipairs(rejected) do
    result.failed[#result.failed + 1] = entry
  end

  local done = { picks = 0, rejects = 0, unflagged = 0, stars = 0, starsRemoved = 0,
    colours = 0, keywordPhotos = 0, keywordsRefused = 0, collectionAdds = 0 }
  for _, item in ipairs(result.applied) do
    if item.pick == 1 then
      done.picks = done.picks + 1
    elseif item.pick == -1 then
      done.rejects = done.rejects + 1
    elseif item.pick == 0 then
      done.unflagged = done.unflagged + 1
    end
    if item.rating == 'clear' then
      done.starsRemoved = done.starsRemoved + 1
    elseif item.rating ~= nil then
      done.stars = done.stars + 1
    end
    if item.label ~= nil then
      done.colours = done.colours + 1
    end
    if item.keywords and #item.keywords > 0 then
      done.keywordPhotos = done.keywordPhotos + 1
    end
    if item.keywordsRefused then
      done.keywordsRefused = done.keywordsRefused + #item.keywordsRefused
    end
    if item.collect and not collectionProblem then
      done.collectionAdds = done.collectionAdds + 1
    end
  end
  result.done = done
  result.collectionProblem = collectionProblem
  return result
end

return Results
