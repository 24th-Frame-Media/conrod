-- Actions.lua -- what each button and menu item does.
--
-- The window and the menu items share this file, so a button does exactly
-- what its menu item does. Reading Lightroom and Conrod changes nothing.
-- Nothing is written to the catalog unless a button was pressed and its
-- summary was confirmed.

local use = ...
local LrTasks = import 'LrTasks'
local App = use 'App'
local Catalog = use 'Catalog'
local Packages = use 'Packages'
local Paths = use 'Paths'
local Presets = use 'Presets'
local Prefs = use 'Prefs'
local Requests = use 'Requests'
local Results = use 'Results'
local Text = use 'Text'
local Ui = use 'Ui'
local Util = use 'Util'

local Actions = {}

-- How long Get results waits for Conrod to write the results, in seconds,
-- and how much of that it waits before it starts Conrod: a Conrod that is
-- running looks at the requests every 2 seconds by itself.
Actions.WAIT_SECONDS = 60
Actions.WAIT_STEP = 1
Actions.QUICK_SECONDS = 6

local safe = Util.pcall

--- What is going on (reading only) --------------------------------------------------------------------

-- Where the photos of a collection are. A refresh must not read thousands of
-- paths again, so the answer is kept in cache per collection and photo count:
-- it is read again only when the collection has more or fewer photos.
local KEPT = 'collections'
local KEPT_MAX = 20

local function collectionFootprint(ctx, cache)
  local view = ctx.view
  local photos = Catalog.viewPhotos(view)
  if not photos then
    return { photos = 0, total = 0, missing = 1, folders = {}, unreadable = true }
  end
  local count = #photos
  local kept = cache and cache[KEPT]
  local key = view.id and ('id ' .. view.id) or ('name ' .. view.name)
  local entry = kept and kept[key]
  if entry and entry.photos == count then
    return entry
  end
  local footprint = Catalog.footprint(ctx.catalog, photos)
  if cache and not footprint.unreadable then
    kept = kept or {}
    local number = 0
    for _ in pairs(kept) do
      number = number + 1
    end
    if number >= KEPT_MAX then
      kept = {}
    end
    kept[key] = footprint
    cache[KEPT] = kept
  end
  return footprint
end

-- Which waiting files belong to the view: those of the folder, or for a
-- collection those of the album that holds its photos. Without an album, a
-- file counts when it holds photos from the collection's folders.
local function matcherFor(ctx)
  local view = ctx.view
  if view.kind == 'folder' then
    return function(info) return Packages.matchesFolder(info, view.path) end
  elseif view.kind == 'collection' then
    local album, footprint = ctx.album, ctx.footprint
    return function(info)
      if album then
        return Packages.belongsToAlbum(info, album)
      end
      if footprint and footprint.total == 0 and footprint.missing > 0 then
        return info.label == view.name
      end
      return footprint ~= nil and Packages.coversFolders(info, footprint)
    end
  end
  return function() return false end
end

-- Gathers everything the window shows. cache (optional) keeps parsed files
-- and where the photos of collections are between calls, so a refresh does
-- not read big files again.
function Actions.gather(cache)
  local ctx = { catalog = Catalog.active() }
  ctx.view = Catalog.view(ctx.catalog)
  ctx.selection = Catalog.selection(ctx.catalog)
  ctx.app = App.info()
  ctx.status = App.status()
  ctx.folders, ctx.foldersProblem = Paths.folders()
  ctx.packages = ctx.folders and Packages.list(ctx.folders, cache) or {}
  local view = ctx.view
  local usableStatus = ctx.status.kind == 'ok'
  if view.kind == 'folder' then
    ctx.album = usableStatus and App.albumForFolder(ctx.status, view.path) or nil
  elseif view.kind == 'collection' then
    if (usableStatus and #ctx.status.albums > 0) or #ctx.packages > 0 then
      ctx.footprint = collectionFootprint(ctx, cache)
      if usableStatus then
        ctx.album = App.albumForCollection(ctx.status, ctx.footprint, view.name)
      end
    end
  end
  ctx.matches = matcherFor(ctx)
  if view.kind == 'folder' or view.kind == 'collection' then
    ctx.waitingResults = Packages.newest(ctx.packages, 'results', ctx.matches)
    ctx.waitingPreset = Packages.newest(ctx.packages, 'preset', ctx.matches)
  end
  return ctx
end

-- How many photos of the collection the album does not hold, for the
-- summary. Nothing for a folder, or when no album was taken.
local function notInAlbum(ctx, rows)
  if ctx.view.kind ~= 'collection' or not ctx.album or ctx.status.kind ~= 'ok' then
    return 0
  end
  return App.notInAlbum(ctx.status, Catalog.footprintOfRows(rows), ctx.album)
end

local function viewIsUsable(view)
  return view.kind == 'folder' or view.kind == 'collection'
end

-- What Conrod says about this folder, as a kind for Text.stateLine.
local function stateOf(ctx)
  if not viewIsUsable(ctx.view) then
    return { kind = 'noView' }
  end
  local status = ctx.status
  if status.kind == 'missing' then
    return { kind = ctx.app.found and 'noNews' or 'noApp' }
  elseif status.kind == 'unreadable' then
    return { kind = 'badNews' }
  elseif status.kind == 'old' then
    return { kind = 'oldNews', age = Text.age(status.age) }
  end
  local album = ctx.album
  if not album then
    if ctx.waitingResults then
      return { kind = 'done', keepers = Packages.keepers(ctx.waitingResults) }
    end
    return { kind = 'notIn' }
  end
  local kind = album.state
  if kind == 'done' then
    return { kind = 'done',
      keepers = ctx.waitingResults and Packages.keepers(ctx.waitingResults) or nil }
  elseif kind == 'scanning' or kind == 'stopped' then
    return { kind = kind, done = album.done, photos = album.photos }
  elseif kind == 'indexed' or kind == 'queued' or kind == 'error' then
    return { kind = kind }
  end
  return { kind = 'badNews' }
end

-- Everything the window needs: its sentences, and which buttons work and why
-- not. Nothing here is guessed: each sentence comes from something read.
function Actions.describe(ctx)
  local view, selection, app = ctx.view, ctx.selection, ctx.app
  local state = stateOf(ctx)
  local canRequest = App.canRequest(app)
  local why = {}

  local function reasonForRequests()
    if not app.found then
      return Text.why.noApp
    end
    if not canRequest then
      return Text.why.tooOld
    end
    return nil
  end

  local can = {}

  -- Cull in Conrod
  if not (viewIsUsable(view) or selection.count > 0) then
    why.cull = Text.why.noView
  else
    why.cull = reasonForRequests()
  end
  can.cull = why.cull == nil

  -- Get results
  if not viewIsUsable(view) then
    why.results = Text.why.noView
  elseif ctx.waitingResults then
    why.results = nil
  elseif state.kind == 'scanning' then
    why.results = Text.why.scanning
  elseif state.kind == 'indexed' or state.kind == 'queued' or state.kind == 'stopped'
    or state.kind == 'error' then
    why.results = Text.why.notFinished
  elseif state.kind == 'notIn' then
    why.results = Text.why.notIn
  elseif state.kind == 'done' then
    why.results = reasonForRequests()
  elseif state.kind == 'noApp' then
    why.results = Text.why.noApp
  elseif state.kind == 'oldNews' then
    why.results = Text.why.oldNews
  elseif state.kind == 'badNews' then
    why.results = Text.why.badNews
  else
    why.results = Text.why.noNews
  end
  can.results = why.results == nil

  -- Apply a preset
  if not viewIsUsable(view) then
    why.preset = Text.why.noView
  elseif not Presets.supported() then
    why.preset = Text.why.noPresetSupport
  elseif not ctx.waitingPreset then
    why.preset = Text.why.noPreset
  end
  can.preset = why.preset == nil

  -- Show this photo in Conrod
  if selection.count < 1 then
    why.show = Text.why.noSelection
  else
    why.show = reasonForRequests()
  end
  can.show = why.show == nil

  local next = Text.nextStep(state.kind)
  if ctx.waitingResults and (state.kind == 'noNews' or state.kind == 'badNews'
    or state.kind == 'oldNews') then
    next = Text.nextStep('done')
  end

  -- One short line under the buttons, for the step that matters now. Each
  -- button also carries its own reason as a tooltip. Nothing is repeated
  -- that the state line and the next step already say.
  local explained = { noApp = true, noNews = true, badNews = true, oldNews = true,
    noView = true, notIn = true, scanning = true }
  local hint = ''
  if not explained[state.kind] then
    for _, key in ipairs({ 'cull', 'results' }) do
      if why[key] and why[key] ~= next then
        hint = why[key]
        break
      end
    end
  end

  return {
    state = state,
    folderLine = Text.folderLine(view),
    stateLine = Text.stateLine(state),
    nextLine = next,
    selectionLine = Text.selectionLine(selection.count),
    hintLine = hint,
    can = can,
    why = why,
    onlySelectedTitle = selection.count > 0 and Text.onlySelected(selection.count) or '',
    showOnlySelected = selection.count > 0 and viewIsUsable(view),
    showSubfolders = view.kind == 'folder',
  }
end

--- Shared steps -------------------------------------------------------------------------------------------------

local function needConrod(app)
  if not app.found then
    Ui.say(Text.app.notFound, 'warning')
    return false
  end
  if not App.canRequest(app) then
    Ui.say(Text.app.tooOld, 'warning')
    return false
  end
  return true
end

local function folderProblem(ctx)
  if not ctx.folders then
    Ui.say(Text.app.noHome, 'warning')
    return true
  end
  return false
end

-- Reads the photos of the folder or collection in view, with a progress bar
-- that can be cancelled. Returns rows, or nil plus 'cancelled' or a cause.
local function readView(context, ctx, includeSub, title)
  local photos, problem = Catalog.viewPhotos(ctx.view, includeSub)
  if not photos then
    return nil, problem
  end
  local progress = Ui.progress(context, title)
  progress:setCaption(Text.photos(#photos))
  local rows, readProblem = Catalog.read(ctx.catalog, photos, progress)
  progress:done()
  return rows, readProblem
end

-- Sends a request and starts or focuses Conrod. Returns true when the request
-- is saved; says what to do when it cannot be sent or Conrod cannot start.
local function launch(app, savedSay)
  local ok, cause = App.launch(app)
  if not ok then
    Ui.problem(savedSay, cause)
    return false
  end
  return true
end

--- Cull in Conrod ---------------------------------------------------------------------------------------------------------

-- opts = { includeSub, onlySelected }
function Actions.cull(context, opts)
  opts = opts or {}
  local ctx = Actions.gather()
  if folderProblem(ctx) or not needConrod(ctx.app) then
    return
  end
  local view, selection = ctx.view, ctx.selection
  local includeSub = opts.includeSub
  if includeSub == nil then
    includeSub = Prefs.get('includeSub') ~= false
  end

  local mode
  if opts.onlySelected and selection.count > 0 then
    mode = 'selection'
  elseif view.kind == 'folder' then
    mode = 'folder'
  elseif view.kind == 'collection' then
    mode = 'collection'
  elseif selection.count > 0 then
    mode = 'selection'
  elseif view.kind == 'several' then
    Ui.say(Text.cull.multipleFolders, 'info')
    return
  else
    Ui.say(Text.cull.needView, 'info')
    return
  end

  local rows, problem
  if mode == 'selection' then
    local progress = Ui.progress(context, Text.name.cull)
    rows, problem = Catalog.read(ctx.catalog, selection.photos, progress)
    progress:done()
  else
    rows, problem = readView(context, ctx, mode == 'folder' and includeSub, Text.name.cull)
  end
  if not rows then
    if problem == 'cancelled' then
      Ui.say(Text.cull.cancelled, 'info')
    else
      Ui.problem(Text.somethingWrong(), problem)
    end
    return
  end
  local files = Catalog.uniqueFiles(rows)
  if #files == 0 then
    Ui.say(Text.cull.nothingToSend, 'info')
    return
  end

  local path, writeProblem
  if mode == 'folder' then
    local marked = {}
    for _, row in ipairs(files) do
      if Catalog.hasMarks(row) then
        marked[#marked + 1] = row
      end
    end
    path, writeProblem = Requests.import({ type = 'folder', name = view.name },
      { { path = view.path, recursive = includeSub } }, marked)
  else
    local folderList = {}
    for _, folder in ipairs(Catalog.foldersOf(files)) do
      folderList[#folderList + 1] = { path = folder, recursive = false }
    end
    local sourceName = mode == 'collection' and view.name or (view.name or 'Selection')
    path, writeProblem = Requests.import({ type = mode, name = sourceName }, folderList, files)
  end
  if not path then
    Ui.problem(Text.app.cannotSend, writeProblem)
    return
  end
  if not launch(ctx.app, Text.app.cannotStartSaved) then
    return
  end
  if mode == 'folder' then
    Ui.say(Text.culledFolder(), 'info')
  else
    Ui.say(Text.culled(#files), 'info')
  end
end

--- Get results -----------------------------------------------------------------------------------------------------------------

local function findResults(ctx)
  return Packages.newest(ctx.packages, 'results', ctx.matches)
end

-- Waits for fresh results that Conrod was asked for (the request sits at
-- requestPath). A running Conrod answers by itself, so Conrod is not started
-- before QUICK_SECONDS have passed; then it is started once, and the wait goes
-- on up to WAIT_SECONDS in all. Returns the new file's info, or nil plus
-- 'timeout', 'cancelled' or 'cannotStart' (and the cause). A request nobody
-- took is taken back, so that it cannot be answered later, unasked.
local function waitForResults(context, ctx, requestPath)
  local before = {}
  for _, info in ipairs(ctx.packages) do
    before[info.path] = true
  end
  local progress = Ui.progress(context, Text.results.waiting)
  progress:setCaption(Text.results.waitingCaption)
  progress:setIndeterminate()
  local waited = 0
  local launched = false
  local found, reason, cause
  while waited < Actions.WAIT_SECONDS do
    if progress:isCanceled() then
      reason = 'cancelled'
      break
    end
    Util.sleep(Actions.WAIT_STEP)
    waited = waited + Actions.WAIT_STEP
    local folders = Paths.folders()
    local list = folders and Packages.list(folders) or {}
    local fresh = {}
    for _, info in ipairs(list) do
      if not before[info.path] then
        fresh[#fresh + 1] = info
      end
    end
    found = findResults({ packages = fresh, matches = ctx.matches })
    if found then
      break
    end
    if not launched and waited >= Actions.QUICK_SECONDS then
      launched = true
      local ok, launchProblem = App.launch(ctx.app)
      if not ok then
        reason, cause = 'cannotStart', launchProblem
        break
      end
    end
  end
  progress:done()
  if found then
    return found
  end
  Paths.removeFile(requestPath)
  return nil, reason or 'timeout', cause
end

local function changedCounts(plan, result)
  local changed = #result.applied
  local notChanged = #plan.items - changed
  return changed, notChanged
end

local function failureDetails(result)
  local lines = {}
  for _, entry in ipairs(result.failed) do
    lines[#lines + 1] = string.format('%s: %s', Util.leafName(entry.item.path or ''),
      tostring(entry.cause))
  end
  if result.stopped and result.cause then
    lines[#lines + 1] = tostring(result.cause)
  end
  return table.concat(lines, '\n')
end

-- The keywords Lightroom does not accept, behind Details.
local function keywordDetails(result)
  local lines = {}
  for _, item in ipairs(result.applied) do
    for _, name in ipairs(item.keywordsRefused or {}) do
      lines[#lines + 1] = string.format('%s: keyword "%s" left out', Util.leafName(item.path or ''), name)
    end
  end
  if #lines == 0 then
    return ''
  end
  return '\n' .. table.concat(lines, '\n')
end

-- opts = { bringIn = { stars, flags, colours, keywords, collection, replace } }
function Actions.getResults(context, opts)
  opts = opts or {}
  local ctx = Actions.gather()
  if folderProblem(ctx) then
    return
  end
  local options = opts.bringIn or Prefs.bringIn()
  local view = ctx.view
  if not viewIsUsable(view) then
    Ui.say(Text.results.needView, 'info')
    return
  end

  local rows, problem = readView(context, ctx, true, Text.results.title)
  if not rows then
    if problem == 'cancelled' then
      Ui.say(Text.results.stoppedWaiting, 'info')
    else
      Ui.problem(Text.somethingWrong(), problem)
    end
    return
  end

  local info, kind = findResults(ctx)
  local album = ctx.album
  -- What the photographer decided in Conrod since the scan ended is only in
  -- Conrod: when it can be asked, it is asked first, even if results are
  -- already waiting.
  local askFirst = album and album.state == 'done' and App.canRequest(ctx.app)
  local olderNote
  if askFirst then
    local path, writeProblem = Requests.results(album.root)
    if not path then
      Ui.problem(Text.app.cannotSend, writeProblem)
      return
    end
    local fresh, reason, cause = waitForResults(context, ctx, path)
    if fresh then
      info = fresh
      kind = Packages.kindOf(fresh)
    elseif reason == 'cancelled' then
      Ui.say(Text.results.stoppedWaiting, 'info')
      return
    elseif info then
      olderNote = Text.results.older(info.created)
    elseif reason == 'cannotStart' then
      Ui.problem(Text.app.cannotStart, cause)
      return
    else
      Ui.say(Text.results.timedOut, 'warning')
      return
    end
  elseif not info then
    if not album then
      if ctx.status.kind ~= 'ok' then
        Ui.say(Text.stateLine(stateOf(ctx)) .. ' ' .. Text.nextStep(stateOf(ctx).kind), 'info')
      else
        Ui.say(Text.results.notIn, 'info')
      end
      return
    end
    if album.state == 'scanning' then
      Ui.say(Text.scanning(album.done, album.photos), 'info')
      return
    elseif album.state ~= 'done' then
      Ui.say(Text.results.notFinished, 'info')
      return
    end
    if not needConrod(ctx.app) then
      return
    end
  end

  if kind == 'tooNew' then
    Ui.problem(Text.packagesTooNew, 'version ' .. tostring(info.version))
    return
  end

  local byPath = Catalog.byPath(rows)
  local plan = Results.plan(info, byPath, options)
  plan.notInAlbum = notInAlbum(ctx, rows)
  if plan.matched == 0 and plan.bad == 0 then
    Ui.say(Text.results.noMatch, 'info')
    return
  end
  local headline = string.format('%s: %s', Text.results.title, view.name or '')
  local preview = Text.resultsPreview(plan, options)
  if olderNote then
    preview = olderNote .. '\n' .. preview
  end
  if #plan.items == 0 then
    Ui.say(preview, 'info')
    return
  end
  if not Ui.confirm(headline, preview, Text.results.apply) then
    return
  end
  if options.flags and plan.rejects > 0 then
    Prefs.set('rejectNoteSeen', true)
  end

  -- The photos may have changed while the summary was open: read them and
  -- plan again, so marks set by hand in the meantime are still kept.
  local freshRows, freshProblem = readView(context, ctx, true, Text.results.title)
  if not freshRows then
    Ui.say(Text.stoppedByUser(0, #plan.items, Text.name.results), 'info')
    return
  end
  plan = Results.plan(info, Catalog.byPath(freshRows), options)

  local progress = Ui.progress(context, Text.name.results)
  progress:setPortionComplete(0, #plan.items)
  local result = Results.apply(ctx.catalog, plan, progress)
  progress:done()

  local changed, notChanged = changedCounts(plan, result)
  local details = failureDetails(result)
  if result.stopped == 'busy' then
    Ui.problem(Text.busy(Text.name.results, changed, notChanged), result.cause .. '\n' .. details)
    return
  elseif result.stopped == 'cancelled' then
    Ui.say(Text.stoppedByUser(changed, notChanged, Text.name.results), 'info')
    return
  end

  local lines = { Text.resultsDone(result.done, options, result.blocks) }
  if #result.failed > 0 then
    lines[#lines + 1] = Text.refused(#result.failed)
  end
  local keywordsOut = result.done.keywordsRefused or 0
  if keywordsOut > 0 then
    lines[#lines + 1] = Text.keywordsLeftOut(keywordsOut, false)
  end
  local complete = #result.failed == 0
  if complete then
    Paths.moveAside(ctx.folders, 'done', info.path, '.done')
    -- Older results of this album are never offered later.
    for _, other in ipairs(ctx.packages) do
      if other.path ~= info.path and Packages.kindOf(other) == 'results'
        and (other.created or 0) <= (info.created or 0)
        and (album and Packages.belongsToAlbum(other, album) or (not album and ctx.matches(other))) then
        Paths.moveAside(ctx.folders, 'done', other.path, '.done')
      end
    end
  end
  if #result.failed > 0 or keywordsOut > 0 then
    Ui.problem(table.concat(lines, ' '), details .. keywordDetails(result))
  else
    Ui.say(table.concat(lines, ' '), 'info')
  end
end

--- Apply a preset ------------------------------------------------------------------------------------------------------------------

function Actions.applyPreset(context, opts)
  local ctx = Actions.gather()
  if folderProblem(ctx) then
    return
  end
  if not Presets.supported() then
    Ui.say(Text.preset.unsupported, 'warning')
    return
  end
  local view = ctx.view
  if not viewIsUsable(view) then
    Ui.say(Text.preset.needView, 'info')
    return
  end
  local rows, problem = readView(context, ctx, true, Text.preset.title)
  if not rows then
    if problem == 'cancelled' then
      Ui.say(Text.stoppedByUser(0, 0, Text.name.preset), 'info')
    else
      Ui.problem(Text.somethingWrong(), problem)
    end
    return
  end

  local info, kind = Packages.newest(ctx.packages, 'preset', ctx.matches)
  if not info then
    Ui.say(Text.preset.none, 'info')
    return
  end
  if kind == 'tooNew' then
    Ui.problem(Text.packagesTooNew, 'version ' .. tostring(info.version))
    return
  end
  local presetInfo, presetProblem = Presets.fromPackage(info.data)
  if not presetInfo then
    Ui.problem(Text.results.unreadable, presetProblem)
    return
  end

  local preset, reason, cause = Presets.find(presetInfo)
  if not preset then
    if reason == 'unreadable' then
      Ui.problem(Text.preset.unreadable, cause)
    elseif reason == 'ambiguous' then
      Ui.say(Text.presetAmbiguous(presetInfo.name, presetInfo.group), 'warning')
    else
      Ui.say(Text.presetMissing(presetInfo.name, presetInfo.group), 'warning')
    end
    return
  end

  local edited = nil
  if not presetInfo.includeEdited then
    local searched, searchProblem = Presets.edited(ctx.catalog)
    if not searched then
      Ui.problem(Text.preset.editsUnknown, searchProblem)
      return
    end
    edited = searched
  end

  local plan = Presets.plan(info, Catalog.byPath(rows), edited, presetInfo.includeEdited)
  local presetName = presetInfo.name
  local okName, objectName = safe(function() return preset:getName() end)
  if okName and type(objectName) == 'string' and objectName ~= '' then
    presetName = objectName
  end
  plan.presetName = presetName
  plan.notInAlbum = notInAlbum(ctx, rows)

  if #plan.toApply == 0 then
    Ui.say(Text.preset.nothing, 'info')
    return
  end
  if not Presets.canApplyTo(plan.toApply[1].photo) then
    Ui.say(Text.preset.unsupported, 'warning')
    return
  end
  if not Ui.confirm(Text.preset.title, Text.presetPreview(plan), Text.preset.apply) then
    return
  end

  local progress = Ui.progress(context, Text.name.preset)
  progress:setPortionComplete(0, #plan.toApply)
  local result = Presets.apply(ctx.catalog, plan, preset, presetName, progress)
  progress:done()

  local changed = #result.applied
  local notChanged = #plan.toApply - changed
  local details = failureDetails(result)
  if result.stopped == 'busy' then
    Ui.problem(Text.busy(Text.name.preset, changed, notChanged), result.cause .. '\n' .. details)
    return
  elseif result.stopped == 'cancelled' then
    Ui.say(Text.stoppedByUser(changed, notChanged, Text.name.preset), 'info')
    return
  end
  local lines = { Text.presetDone(changed, presetName, result.blocks) }
  if #result.failed > 0 then
    lines[#lines + 1] = Text.refused(#result.failed)
    Ui.problem(table.concat(lines, ' '), details)
    return
  end
  Paths.moveAside(ctx.folders, 'done', info.path, '.done')
  Ui.say(table.concat(lines, ' '), 'info')
end

--- Show this photo in Conrod ------------------------------------------------------------------------------------------------------------

function Actions.showPhoto(context)
  local ctx = Actions.gather()
  if folderProblem(ctx) then
    return
  end
  local target = ctx.selection.target
  if not target then
    Ui.say(Text.show.needPhoto, 'info')
    return
  end
  if not needConrod(ctx.app) then
    return
  end
  local ok, path = safe(function() return target:getRawMetadata('path') end)
  if not ok or type(path) ~= 'string' or path == '' then
    Ui.problem(Text.somethingWrong(), tostring(path))
    return
  end
  local written, writeProblem = Requests.open(path)
  if not written then
    Ui.problem(Text.app.cannotSend, writeProblem)
    return
  end
  if launch(ctx.app, Text.app.cannotStartSaved) then
    Ui.note(Text.show.sent)
  end
end

--- Send my stars and flags to Conrod ---------------------------------------------------------------------------------------------------------

function Actions.sendMarks(context)
  local ctx = Actions.gather()
  if folderProblem(ctx) then
    return
  end
  local ok, photos = safe(function() return ctx.catalog:getTargetPhotos() end)
  if not ok or type(photos) ~= 'table' or #photos == 0 then
    Ui.say(Text.send.needPhotos, 'info')
    return
  end
  local progress = Ui.progress(context, Text.name.send)
  local rows, problem = Catalog.read(ctx.catalog, photos, progress)
  progress:done()
  if not rows then
    Ui.say(Text.cull.cancelled, 'info')
    return
  end
  local files = Catalog.uniqueFiles(rows)
  if #files == 0 then
    Ui.say(Text.send.nothing, 'warning')
    return
  end
  local label, root = ctx.view.name, ctx.view.path
  if not root then
    local parents = Catalog.foldersOf(files)
    if #parents == 1 then
      root = parents[1]
    end
  end
  label = label or (root and Util.leafName(root)) or 'Lightroom'
  local path, writeProblem = Requests.marks(label, root, files)
  if not path then
    Ui.problem(Text.app.cannotSend, writeProblem)
    return
  end
  Ui.say(Text.marksSent(#files), 'info')
end

--- For the Plug-in Manager page ---------------------------------------------------------------------------------------------------------------

-- What is waiting in out\, newest first, for the Troubleshooting part.
function Actions.waiting()
  local folders = Paths.folders()
  if not folders then
    return {}
  end
  return Packages.list(folders)
end

return Actions
