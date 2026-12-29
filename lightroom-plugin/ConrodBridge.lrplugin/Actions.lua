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
-- How many albums one press of Get results asks Conrod about. A view that
-- spans more (a drive root over thirty albums) asks the closest ones, as
-- App.albumsOfView orders them; the rest only count through the results that
-- already wait for them. The wait is bounded as a whole, not per album.
Actions.MAX_ASKED = 10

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
    local albums, footprint = ctx.albums or {}, ctx.footprint
    return function(info)
      if #albums > 0 then
        for _, album in ipairs(albums) do
          if Packages.belongsToAlbum(info, album) then
            return true
          end
        end
        return false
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
  ctx.albums = {}
  if view.kind == 'folder' then
    if usableStatus then
      ctx.albums = App.albumsOfView(ctx.status, view)
    end
  elseif view.kind == 'collection' then
    if (usableStatus and #ctx.status.albums > 0) or #ctx.packages > 0 then
      ctx.footprint = collectionFootprint(ctx, cache)
      if usableStatus then
        ctx.albums = App.albumsOfView(ctx.status, view, ctx.footprint)
      end
    end
  end
  ctx.album = App.primaryAlbum(ctx.albums, view)
  for _, album in ipairs(ctx.albums) do
    if album.state == 'done' then
      ctx.anyDone = true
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
local function notInAlbum(ctx, rows, info)
  if ctx.view.kind ~= 'collection' or ctx.status.kind ~= 'ok' then
    return 0
  end
  local album = ctx.album
  for _, candidate in ipairs(ctx.albums) do
    if info and Packages.belongsToAlbum(info, candidate) then
      album = candidate
      break
    end
  end
  if not album then
    return 0
  end
  return App.notInAlbum(ctx.status, Catalog.footprintOfRows(rows), album)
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
  elseif ctx.anyDone then
    -- Some album of the view is finished, whatever the one the line speaks of
    -- is doing: the button must not say no.
    why.results = reasonForRequests()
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
  local again = false
  local footprint = Catalog.footprintOfRows(files)
  for _, album in ipairs(ctx.status.kind == 'ok' and ctx.status.albums or {}) do
    if album.state == 'done' and App.notInAlbum(ctx.status, footprint, album) == 0 then
      again = true
    end
  end
  if again then
    Ui.say(Text.culledAgain(mode ~= 'folder' and #files or nil), 'info')
  elseif mode == 'folder' then
    Ui.say(Text.culledFolder(), 'info')
  else
    Ui.say(Text.culled(#files), 'info')
  end
end

--- Get results -----------------------------------------------------------------------------------------------------------------

-- Is this results file the album's? By its number (the album's own), else by
-- its folder; a file that names no album at all (an older Conrod) counts for
-- an album when it belongs to the view.
local function speaksFor(ctx, info, album)
  if Packages.belongsToAlbum(info, album) then
    return true
  end
  return info.albumId == nil and ctx.matches(info)
end

-- Waits for fresh results that Conrod was asked for: asks is a list of
-- { album, path }, path being where that album's request sits. A running
-- Conrod answers by itself, so Conrod is not started before QUICK_SECONDS
-- have passed without any answer; then it is started once, and the wait goes
-- on, for all albums together, up to WAIT_SECONDS in all. Sets ask.fresh to
-- the new file's info of each album that answered. Returns nil, or
-- 'timeout', 'cancelled' or 'cannotStart' (and the cause) when some did not.
-- A request nobody took is taken back, so that it cannot be answered later,
-- unasked.
local function waitForResults(context, ctx, asks)
  local before = {}
  for _, info in ipairs(ctx.packages) do
    before[info.path] = true
  end
  local progress = Ui.progress(context, Text.results.waiting)
  progress:setCaption(Text.results.waitingCaption)
  progress:setIndeterminate()
  local waited = 0
  local launched = false
  local answered = 0
  local reason, cause
  while waited < Actions.WAIT_SECONDS and answered < #asks do
    if progress:isCanceled() then
      reason = 'cancelled'
      break
    end
    Util.sleep(Actions.WAIT_STEP)
    waited = waited + Actions.WAIT_STEP
    local folders = Paths.folders()
    local list = folders and Packages.list(folders) or {}
    for _, ask in ipairs(asks) do
      if not ask.fresh then
        for _, info in ipairs(list) do
          local kind = Packages.kindOf(info)
          if not before[info.path] and (kind == 'results' or kind == 'tooNew')
            and speaksFor(ctx, info, ask.album) then
            ask.fresh = info
            answered = answered + 1
            break
          end
        end
      end
    end
    if answered == 0 and not launched and waited >= Actions.QUICK_SECONDS then
      launched = true
      local ok, launchProblem = App.launch(ctx.app)
      if not ok then
        reason, cause = 'cannotStart', launchProblem
        break
      end
    end
  end
  progress:done()
  for _, ask in ipairs(asks) do
    if not ask.fresh then
      Paths.removeFile(ask.path)
    end
  end
  if answered == #asks then
    return nil
  end
  return reason or 'timeout', cause
end

-- What an album is called to a photographer.
local function nameOf(album)
  if album.label and album.label ~= '' then
    return album.label
  end
  return Util.leafName(album.root)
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

  local albums = ctx.albums
  local used = {}
  local olderNote, notReady, silent = nil, {}, {}
  if #albums == 0 then
    local info, kind = Packages.newest(ctx.packages, 'results', ctx.matches)
    if not info then
      if ctx.status.kind ~= 'ok' then
        Ui.say(Text.stateLine(stateOf(ctx)) .. ' ' .. Text.nextStep(stateOf(ctx).kind), 'info')
      else
        Ui.say(Text.results.notIn, 'info')
      end
      return
    end
    used[1] = { info = info, kind = kind }
  else
    -- Every album that can hold photos of the view speaks for its own photos.
    local entries, asks = {}, {}
    local canAsk = App.canRequest(ctx.app)
    for _, album in ipairs(albums) do
      local old, oldKind = Packages.newest(ctx.packages, 'results', function(info)
        return speaksFor(ctx, info, album)
      end)
      local entry = { album = album, info = old, kind = oldKind }
      entries[#entries + 1] = entry
      -- What the photographer decided in Conrod since the scan ended is only
      -- in Conrod: a finished album is asked first, even if results already
      -- wait for it.
      if album.state == 'done' and canAsk and #asks < Actions.MAX_ASKED then
        local path, writeProblem = Requests.results(album.root, album.id)
        if not path then
          for _, ask in ipairs(asks) do
            Paths.removeFile(ask.path)
          end
          Ui.problem(Text.app.cannotSend, writeProblem)
          return
        end
        entry.ask = { album = album, path = path }
        asks[#asks + 1] = entry.ask
      end
    end
    local reason, cause
    if #asks > 0 then
      reason, cause = waitForResults(context, ctx, asks)
    end
    if reason == 'cancelled' then
      Ui.say(Text.results.stoppedWaiting, 'info')
      return
    end
    local older = {}
    for _, entry in ipairs(entries) do
      local album = entry.album
      if entry.ask and entry.ask.fresh then
        entry.info, entry.kind = entry.ask.fresh, Packages.kindOf(entry.ask.fresh)
        used[#used + 1] = entry
      elseif entry.info then
        -- Nothing newer came: what waits is used, and says how old it is.
        if entry.ask then
          older[#older + 1] = entry
        end
        used[#used + 1] = entry
      elseif entry.ask then
        silent[#silent + 1] = nameOf(album)
      elseif album.state ~= 'done' then
        notReady[#notReady + 1] = nameOf(album)
      end
    end
    if #used == 0 then
      if reason == 'cannotStart' then
        Ui.problem(Text.app.cannotStart, cause)
      elseif reason == 'timeout' then
        Ui.say(Text.results.timedOut, 'warning')
      else
        local album = ctx.album
        if album.state == 'scanning' then
          Ui.say(Text.scanning(album.done, album.photos), 'info')
        elseif album.state ~= 'done' then
          Ui.say(Text.results.notFinished, 'info')
        else
          needConrod(ctx.app)
        end
      end
      return
    end
    -- An album one folder up is asked too, because it could hold these photos.
    -- When it holds none of them it has no part in this: nothing is said of
    -- its photos, and its results stay for the folder they belong to.
    local byPath = Catalog.byPath(rows)
    local function touching(list)
      local kept = {}
      for _, entry in ipairs(list) do
        if entry.kind ~= 'results' or Results.touches(entry.info, byPath) then
          kept[#kept + 1] = entry
        end
      end
      return kept
    end
    local kept = touching(used)
    if #kept > 0 then
      used, older = kept, touching(older)
    end
    if #older > 0 then
      local oldest, names = nil, {}
      for _, entry in ipairs(older) do
        names[#names + 1] = nameOf(entry.album)
        if not oldest or (entry.info.created or 0) < oldest then
          oldest = entry.info.created or 0
        end
      end
      if #older == #used then
        olderNote = Text.results.older(oldest)
      else
        olderNote = Text.resultsOlderFor(names, oldest)
      end
    end
  end

  -- The newest album speaks first: a photo that two albums hold comes from it.
  table.sort(used, function(a, b)
    local first = a.album and a.album.id or 0
    local second = b.album and b.album.id or 0
    return first > second
  end)
  local infos, seen = {}, {}
  for _, entry in ipairs(used) do
    if entry.kind == 'tooNew' then
      Ui.problem(Text.packagesTooNew, 'version ' .. tostring(entry.info.version))
      return
    end
    if not seen[entry.info.path] then
      seen[entry.info.path] = true
      infos[#infos + 1] = entry.info
    end
  end

  local function planFor(viewRows)
    local made = Results.planAll(infos, Catalog.byPath(viewRows), options)
    if view.kind == 'collection' and #albums > 0 then
      local without = 0
      for _, row in ipairs(viewRows) do
        if not row.copy and not made.claimed[row] then
          without = without + 1
        end
      end
      made.noResults = without
    end
    return made
  end

  local plan = planFor(rows)
  if plan.matched == 0 and plan.bad == 0 then
    Ui.say(Text.results.noMatch, 'info')
    return
  end
  local headline = string.format('%s: %s', Text.results.title, view.name or '')
  local preview = Text.resultsPreview(plan, options)
  local notes = {}
  if olderNote then
    notes[#notes + 1] = olderNote
  end
  for _, info in ipairs(infos) do
    if info.data.entry_list_unread == true then
      notes[#notes + 1] = Text.results.entryListUnread
      break
    end
  end
  if #notReady > 0 then
    notes[#notes + 1] = Text.albumsNotReady(notReady)
  end
  if #silent > 0 then
    notes[#notes + 1] = Text.albumsSilent(silent)
  end
  if #notes > 0 then
    preview = table.concat(notes, '\n') .. '\n' .. preview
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
  plan = planFor(freshRows)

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
  local complete = #result.failed == 0
  if complete then
    -- What was used, and every older result of the same albums, is put away:
    -- it is never offered later.
    local away = {}
    for _, entry in ipairs(used) do
      away[entry.info.path] = true
      Paths.moveAside(ctx.folders, 'done', entry.info.path, '.done')
    end
    for _, other in ipairs(ctx.packages) do
      if not away[other.path] and Packages.kindOf(other) == 'results' then
        for _, entry in ipairs(used) do
          local mine
          if entry.album then
            mine = speaksFor(ctx, other, entry.album)
          else
            mine = ctx.matches(other)
          end
          if mine and (other.created or 0) <= (entry.info.created or 0) then
            away[other.path] = true
            Paths.moveAside(ctx.folders, 'done', other.path, '.done')
            break
          end
        end
      end
    end
  end
  if #result.failed > 0 then
    Ui.problem(table.concat(lines, ' '), details)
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
  plan.notInAlbum = notInAlbum(ctx, rows, info)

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
