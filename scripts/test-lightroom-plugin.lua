-- test-lightroom-plugin.lua -- runs the real Conrod Bridge plug-in files
-- under plain Lua 5.1 with stubbed Lr* modules, scripted dialogs and a
-- virtual bridge folder. No Lightroom is involved.
--
-- Run from the repository root:
--   nix shell nixpkgs#lua5_1 -c lua scripts/test-lightroom-plugin.lua
--
-- Prints one line per test and exits non-zero on any failure. Temporary
-- bridge folders live only in the stubs below; nothing on disk is touched.

local scriptPath = 'scripts/test-lightroom-plugin.lua'
if type(arg) == 'table' and type(arg[0]) == 'string' and arg[0] ~= '' then
  scriptPath = arg[0]
end
local scriptDirectory = scriptPath:match('^(.*)[/\\][^/\\]+$') or '.'
if scriptDirectory == '' then
  scriptDirectory = '.'
end
local pluginDir = scriptDirectory
  .. '/../lightroom-plugin/ConrodBridge.lrplugin'

local TestJson = dofile(pluginDir .. '/Json.lua')

local HOME_ROOT = '/conrod-test-home'

-- Real Lightroom Classic has no os.getenv, os.difftime, os.rename,
-- os.remove, os.execute, os.exit, print or setfenv. The plug-in finds the
-- bridge folder from LrPathUtils.getStandardFilePath('home') instead (the
-- stub returns the virtual home, so a test run can never touch a real
-- bridge folder). inLrEnv() nils the missing globals while plug-in code
-- loads and runs, matching real Lightroom.
local function inLrEnv(func, ...)
  local savedGetenv, savedDifftime = os.getenv, os.difftime
  local savedRename, savedRemove = os.rename, os.remove
  local savedExecute, savedExit = os.execute, os.exit
  local savedPrint, savedSetfenv = _G.print, _G.setfenv
  os.getenv, os.difftime = nil, nil
  os.rename, os.remove = nil, nil
  os.execute, os.exit = nil, nil
  _G.print, _G.setfenv = nil, nil
  local ok, first, second, third = pcall(func, ...)
  os.getenv, os.difftime = savedGetenv, savedDifftime
  os.rename, os.remove = savedRename, savedRemove
  os.execute, os.exit = savedExecute, savedExit
  _G.print, _G.setfenv = savedPrint, savedSetfenv
  if not ok then
    error(first, 0)
  end
  return first, second, third
end

--- Virtual file system ---------------------------------------------------------

local files, dirs

local function addDir(path)
  local current = ''
  for part in path:gmatch('[^/]+') do
    current = current .. '/' .. part
    dirs[current] = true
  end
end

local function bridgeDir(leaf)
  return HOME_ROOT .. '/.conrod/bridge/' .. leaf
end

local function leafOf(path)
  local cleaned = tostring(path):gsub('[/\\]+$', '')
  return cleaned:match('[^/\\]+$') or cleaned
end

local function anyFileIn(directory, leafPrefix, leafSuffix)
  local prefix = directory .. '/'
  for path in pairs(files) do
    if path:sub(1, #prefix) == prefix then
      local leaf = path:sub(#prefix + 1)
      if not leaf:find('/') and leaf:sub(1, #leafPrefix) == leafPrefix
        and leaf:sub(-#leafSuffix) == leafSuffix then
        return path
      end
    end
  end
  return nil
end

--- Scenario state ---------------------------------------------------------------

local currentCatalog, currentFolders
local presetFoldersCalls, homePathValue, yieldCalls = 0, nil, 0
local tasks, taskErrors, currentTask, clockNow, sleepCount
local sleepHook, answerRequests, answeredCount, silentAlbums
local modalAnswers, confirmAnswers, openPanelResult
local dialogs, shown, windows, executed, executeCode, bezels, revealed
local prefsStore, cancelAtCheck, cancelTitle, cancelScopeIndex, progressScopes
local confirmHook, ioFailWrites, sleptTotal, directReads, batchSizes
local presetByIdCalls
local currentScreen = 'Unsorted'
local zoneOverride = nil
local allShown = {}

local function resetScenario()
  files = {}
  dirs = {}
  addDir(bridgeDir('in'))
  addDir(bridgeDir('out'))
  addDir(bridgeDir('done'))
  addDir(bridgeDir('failed'))
  addDir(bridgeDir('status'))
  currentCatalog = nil
  currentFolders = {}
  presetFoldersCalls = 0
  homePathValue = HOME_ROOT
  yieldCalls = 0
  tasks, taskErrors, currentTask = {}, {}, nil
  clockNow, sleepCount, sleepHook = 1000000, 0, nil
  answerRequests, answeredCount, silentAlbums = true, 0, {}
  modalAnswers, confirmAnswers = {}, {}
  openPanelResult = nil
  dialogs, shown, windows, executed, bezels, revealed = {}, {}, {}, {}, {}, {}
  executeCode = 0
  prefsStore = {}
  cancelAtCheck, cancelTitle, cancelScopeIndex = nil, nil, nil
  progressScopes = {}
  confirmHook, ioFailWrites = nil, false
  sleptTotal, directReads, batchSizes = 0, 0, {}
  presetByIdCalls = {}
end

-- The plug-in writes its own files with io.open. Paths under the virtual home
-- go to the virtual file system; anything else is the real io.open.
local realIoOpen = io.open
io.open = function(path, mode)
  if type(path) == 'string' and path:sub(1, #HOME_ROOT) == HOME_ROOT then
    local reading = type(mode) == 'string' and mode:find('r', 1, true)
    if reading then
      if files[path] == nil then
        return nil, path .. ': No such file or directory'
      end
      local text = files[path]
      return {
        read = function() return text end,
        close = function() return true end,
        lines = function() return function() return nil end end,
      }
    end
    if ioFailWrites then
      return nil, path .. ': Permission denied'
    end
    local parent = path:match('^(.*)/[^/]+$')
    if not dirs[parent] then
      return nil, path .. ': No such file or directory'
    end
    local buffer = {}
    return {
      write = function(self, text)
        buffer[#buffer + 1] = text
        return self
      end,
      close = function()
        files[path] = table.concat(buffer)
        return true
      end,
    }
  end
  return realIoOpen(path, mode)
end

--- Lightroom stubs ---------------------------------------------------------------

-- Lightroom runs plug-in code as cooperative tasks. Calls that wait for
-- Lightroom (dialogs, write blocks, creating keywords and collections, ...)
-- yield. A plain pcall is a C function and Lua 5.1 cannot yield across it,
-- so a yielding call inside a plain pcall fails with "attempt to yield across
-- metamethod/C-call boundary"; LrTasks.pcall is the one that lets it
-- through. The stand-in tasks are coroutines, so the same thing happens here.
local function mayYield()
  if coroutine.running() then
    coroutine.yield()
  end
end

local function taskPcall(func, ...)
  local co = coroutine.create(func)
  local args = { ... }
  while true do
    local results = { coroutine.resume(co, unpack(args)) }
    if not results[1] then
      return false, results[2]
    end
    if coroutine.status(co) == 'dead' then
      return true, unpack(results, 2)
    end
    args = { coroutine.yield(unpack(results, 2)) }
  end
end

-- The write block that is running, if any. Lightroom refuses changes made
-- outside one. A value Lightroom refuses does not raise where it is set: the
-- error is raised when the block ENDS, it names no photo, no pcall inside
-- the block can catch it, and everything the block did is undone (proven in
-- Lightroom Classic 16.0.1 with rating 0 and with label = nil). The stand-in
-- does the same.
local activeBlock = nil

local function inBlock()
  if not activeBlock then
    error('This function may only be called from within a write access gate.', 3)
  end
end

local function touch(photo)
  inBlock()
  if not activeBlock.saved[photo] then
    local keywords = {}
    for index, keyword in ipairs(photo._keywordsAdded) do
      keywords[index] = keyword
    end
    activeBlock.saved[photo] = {
      rating = photo._rating,
      pick = photo._pick,
      label = photo._label,
      labelCustom = photo._labelCustom,
      edited = photo._edited,
      keywords = keywords,
      presetCalls = #photo._presetCalls,
      setLog = #photo._setLog,
      sets = {},
    }
    for key, value in pairs(photo._sets) do
      activeBlock.saved[photo].sets[key] = value
    end
    activeBlock.order[#activeBlock.order + 1] = photo
  end
end

local function refuse(message)
  activeBlock.poisoned = activeBlock.poisoned or message
end

local function onUndo(func)
  inBlock()
  activeBlock.undo[#activeBlock.undo + 1] = func
end

local VALID_LABELS = { red = true, yellow = true, green = true, blue = true, purple = true }

local function makePhoto(path, opts)
  opts = opts or {}
  local photo = {
    _path = path,
    _isVirtualCopy = opts.virtualCopy or false,
    _isVideo = opts.video or false,
    _rating = opts.rating,
    _pick = opts.pick,
    _label = opts.label,
    _labelCustom = opts.customLabel or false,
    _sets = {},
    _setLog = {},
    _keywordsAdded = {},
    _presetCalls = {},
    _presetAttempts = 0,
    _edited = opts.edited or false,
    _failPreset = opts.failPreset or false,
    _failSets = opts.failSets or false,
    _selected = opts.selected or false,
  }
  function photo:isSelected()
    return self._selected
  end
  function photo:getRawMetadata(key)
    if not self._batching then
      directReads = directReads + 1
    end
    if key == 'path' then
      return self._path
    elseif key == 'isVirtualCopy' then
      return self._isVirtualCopy
    elseif key == 'isVideo' then
      return self._isVideo
    elseif key == 'rating' then
      return self._rating
    elseif key == 'pickStatus' then
      return self._pick or 0
    elseif key == 'colorNameForLabel' then
      -- A photo with no colour reports "gray"; a custom label reads "white".
      if self._labelCustom then
        return 'white'
      end
      return self._label or 'gray'
    elseif key == 'fileName' then
      return leafOf(self._path)
    end
    return nil
  end
  function photo:setRawMetadata(key, value)
    touch(self)
    local poisonedBefore = activeBlock.poisoned
    if self._failSets then
      refuse('setRawMetadata failed (injected)')
      return
    end
    if key == 'rating' then
      if value ~= nil and (type(value) ~= 'number' or value < 1 or value > 5
        or value % 1 ~= 0) then
        refuse('Invalid rating: ' .. tostring(value))
      end
    elseif key == 'pickStatus' then
      if value ~= -1 and value ~= 0 and value ~= 1 then
        refuse('Invalid pick status: ' .. tostring(value))
      end
    elseif key == 'colorNameForLabel' or key == 'label' then
      if value == nil and key == 'label' then
        refuse('Invalid label: nil')
      elseif value == nil then
        refuse('Invalid color label: nil')
      end
    else
      refuse('Unknown or read-only key: ' .. tostring(key))
    end
    if activeBlock.poisoned ~= poisonedBefore then
      return
    end
    self._sets[key] = value
    self._setLog[#self._setLog + 1] = { key = key, value = value }
    if key == 'rating' then
      self._rating = value
    elseif key == 'pickStatus' then
      self._pick = value
    elseif key == 'colorNameForLabel' or key == 'label' then
      -- 'none' and '' clear the colour; the five colour names set it; any
      -- other text (including 'gray' and 'grey') sets a custom label.
      if value == 'none' or value == '' then
        self._label, self._labelCustom = nil, false
      elseif VALID_LABELS[value] then
        self._label, self._labelCustom = value, false
      else
        self._label, self._labelCustom = nil, true
      end
    end
  end
  function photo:addKeyword(keyword)
    touch(self)
    self._keywordsAdded[#self._keywordsAdded + 1] = keyword
  end
  function photo:applyDevelopPreset(preset, plugin, amount, updateAI)
    touch(self)
    self._presetAttempts = self._presetAttempts + 1
    self._presetCalls[#self._presetCalls + 1] = {
      preset = preset,
      plugin = plugin,
      amount = amount,
      updateAI = updateAI,
    }
    if self._failPreset then
      refuse('applyDevelopPreset failed for ' .. self._path)
    end
    self._edited = true
  end
  return photo
end

local function makeFolder(name)
  local folder = { _name = name, _presets = {} }
  function folder:getName()
    return self._name
  end
  function folder:getDevelopPresets()
    if self._failPresets then
      error('getDevelopPresets failed (injected)')
    end
    return self._presets
  end
  return folder
end

local function buildPresetFolders(specs)
  local folders, presets = {}, {}
  local byGroup = {}
  currentPresetByUuid = {}
  for _, spec in ipairs(specs or {}) do
    local groupKey = spec.group or ''
    local folder = byGroup[groupKey]
    if not folder then
      folder = makeFolder(spec.group or 'User Presets')
      byGroup[groupKey] = folder
      folders[#folders + 1] = folder
    end
    if spec.failPresets then
      folder._failPresets = true
    end
    local preset = {
      _name = spec.name,
      _uuid = spec.uuid,
      _folder = folder,
      _file = spec.file or ('D:\\Presets\\' .. spec.name .. '.xmp'),
    }
    function preset:getName()
      return self._name
    end
    function preset:getUuid()
      -- Real Lightroom: getUuid() is NOT the crs:UUID of the preset file.
      -- Return an unrelated id so a plug-in that trusts it fails here.
      return 'unrelated-uuid-not-from-the-file'
    end
    function preset:getFile()
      return self._file
    end
    function preset:getParent()
      return self._folder
    end
    folder._presets[#folder._presets + 1] = preset
    presets[#presets + 1] = preset
    if spec.uuid then
      currentPresetByUuid[spec.uuid] = preset
    end
  end
  return folders, presets
end

local function makeCatalog(photos)
  local catalog = {
    _photos = photos,
    _findPhotosCalls = 0,
    _findPhotosArgs = nil,
    _findPhotosError = false,
    _failWriteOnCall = nil,
    _abortWriteOnCall = nil,
    _throwWriteOnCall = nil,
    _writeReturnNil = false,
    _writeCalls = 0,
    _writeNames = {},
    _writeLog = {},
    _collectionSets = {},
    _keywords = {},
  }
  function catalog:getAllPhotos()
    return self._photos
  end
  -- Real Lightroom: with nothing selected getTargetPhotos() returns the whole
  -- filmstrip, and getTargetPhoto() is nil.
  function catalog:getTargetPhoto()
    return self._selection and self._selection[1] or nil
  end
  function catalog:getTargetPhotos()
    if self._selection and #self._selection > 0 then
      return self._selection
    end
    return self._filmstrip or self._photos
  end
  function catalog:getActiveSources()
    self._sourceTimes = self._sourceTimes or {}
    self._sourceTimes[#self._sourceTimes + 1] = clockNow
    self._writesAtRead = self._writeCalls
    if self._sourcesFail then
      error('getActiveSources failed (injected)')
    end
    return self._activeSources or {}
  end
  function catalog:batchGetRawMetadata(photosArg, keys)
    mayYield()
    batchSizes[#batchSizes + 1] = #photosArg
    local result = {}
    for _, photo in ipairs(photosArg) do
      result[photo] = {}
      photo._batching = true
      for _, key in ipairs(keys or {}) do
        result[photo][key] = photo:getRawMetadata(key)
      end
      photo._batching = false
    end
    return result
  end
  function catalog:findPhotos(args)
    mayYield()
    self._findPhotosCalls = self._findPhotosCalls + 1
    self._findPhotosArgs = args
    if self._findPhotosError then
      error('hasAdjustments search failed (injected)')
    end
    local desc = args and args.searchDesc or {}
    if desc.criteria ~= 'hasAdjustments' or desc.operation ~= 'isTrue'
      or desc.value ~= true then
      error('unexpected findPhotos searchDesc form')
    end
    local found = {}
    for _, photo in ipairs(self._photos) do
      if photo._edited then
        found[#found + 1] = photo
      end
    end
    return found
  end
  function catalog:withWriteAccessDo(actionName, func, timeoutParams)
    mayYield()
    self._writeCalls = self._writeCalls + 1
    self._writeNames[#self._writeNames + 1] = actionName
    if self._abortWriteOnCall == self._writeCalls then
      return 'aborted'
    end
    if self._neverRuns then
      return nil
    end
    if self._failWriteOnCall == self._writeCalls then
      error('write access failed (injected)')
    end
    local block = { saved = {}, order = {}, poisoned = nil, undo = {} }
    activeBlock = block
    local co = coroutine.create(func)
    local ok, problem = true, nil
    while true do
      local resumed, value = coroutine.resume(co)
      if not resumed then
        ok, problem = false, value
        break
      end
      if coroutine.status(co) == 'dead' then
        break
      end
    end
    activeBlock = nil
    local failure = nil
    if not ok then
      failure = problem
    elseif block.poisoned then
      failure = block.poisoned
    elseif self._throwWriteOnCall == self._writeCalls
      or self._throwWriteAlways then
      failure = 'write block failed after running (injected)'
    end
    self._writeLog[#self._writeLog + 1] = {
      name = actionName, touched = #block.order, failed = failure ~= nil,
    }
    if failure then
      -- Lightroom rolls the whole block back: nothing in it is kept.
      for _, photo in ipairs(block.order) do
        local saved = block.saved[photo]
        photo._rating, photo._pick, photo._label = saved.rating, saved.pick, saved.label
        photo._labelCustom = saved.labelCustom
        while #photo._setLog > saved.setLog do
          photo._setLog[#photo._setLog] = nil
        end
        photo._edited = saved.edited
        photo._keywordsAdded = saved.keywords
        while #photo._presetCalls > saved.presetCalls do
          photo._presetCalls[#photo._presetCalls] = nil
        end
        photo._sets = saved.sets
      end
      for index = #block.undo, 1, -1 do
        block.undo[index]()
      end
      error(failure, 0)
    end
    if self._writeReturnNil then
      return nil
    end
    return 'executed'
  end
  function catalog:getPath()
    return HOME_ROOT .. '/catalog.lrcat'
  end
  function catalog:getChildCollectionSets()
    local sets = {}
    -- A smart collection can show up here; it has no child collections.
    if self._smartSet then
      sets[#sets + 1] = self._smartSet
    end
    for _, set in ipairs(self._collectionSets) do
      sets[#sets + 1] = set
    end
    return sets
  end
  function catalog:createCollectionSet(name, parent, canReturnPrior)
    mayYield()
    inBlock()
    for _, set in ipairs(self._collectionSets) do
      if set._name == name then
        if canReturnPrior then
          return set
        end
        error('a collection set with that name already exists')
      end
    end
    local set = { _name = name, _children = {} }
    function set:getName()
      return self._name
    end
    function set:getChildCollections()
      return self._children
    end
    self._collectionSets[#self._collectionSets + 1] = set
    onUndo(function()
      for index, candidate in ipairs(self._collectionSets) do
        if candidate == set then
          table.remove(self._collectionSets, index)
          break
        end
      end
    end)
    return set
  end
  function catalog:createCollection(name, parent, canReturnPrior)
    mayYield()
    inBlock()
    for _, child in ipairs(parent._children) do
      if child._name == name then
        if canReturnPrior then
          return child
        end
        error('a collection with that name already exists')
      end
    end
    local collection = { _name = name, _added = {} }
    function collection:getName()
      return self._name
    end
    function collection:addPhotos(photosArg)
      inBlock()
      local before = #self._added
      for _, photo in ipairs(photosArg) do
        self._added[#self._added + 1] = photo
      end
      onUndo(function()
        while #self._added > before do
          self._added[#self._added] = nil
        end
      end)
    end
    parent._children[#parent._children + 1] = collection
    onUndo(function()
      for index, candidate in ipairs(parent._children) do
        if candidate == collection then
          table.remove(parent._children, index)
          break
        end
      end
    end)
    return collection
  end
  function catalog:createKeyword(name, synonyms, includeOnExport, parent,
    returnExisting)
    mayYield()
    inBlock()
    -- Lightroom refuses an empty name, and says so only when the block ends.
    if type(name) ~= 'string' or name == '' then
      refuse('Invalid keyword name: ' .. tostring(name))
      return nil
    end
    local existing = self._keywords[name]
    if existing then
      if returnExisting then
        return existing
      end
      error('a keyword with that name already exists')
    end
    local keyword = { _name = name }
    function keyword:getName()
      return self._name
    end
    self._keywords[name] = keyword
    onUndo(function() self._keywords[name] = nil end)
    return keyword
  end
  return catalog
end

--- Lightroom: sources, application, files ------------------------------------------

local function folderSource(path, photos, subPhotos)
  local source = { _path = path, _photos = photos, _sub = subPhotos or photos }
  function source:getPath()
    return self._path
  end
  function source:getName()
    return leafOf(self._path)
  end
  function source:getPhotos(includeChildren)
    mayYield()
    if includeChildren then
      return self._sub
    end
    return self._photos
  end
  return source
end

local function collectionSource(name, photos, smart, id)
  local source = { _name = name, _photos = photos, _smart = smart or false, localIdentifier = id }
  function source:getName()
    return self._name
  end
  function source:isSmartCollection()
    return self._smart
  end
  function source:getPhotos()
    mayYield()
    return self._photos
  end
  return source
end


local LrApplication = {
  activeCatalog = function()
    return currentCatalog
  end,
  developPresetByUuid = function(uuid)
    presetByIdCalls[#presetByIdCalls + 1] = uuid
    return nil
  end,
  developPresetFolders = function()
    presetFoldersCalls = presetFoldersCalls + 1
    return currentFolders
  end,
  versionTable = function()
    return { major = 14, minor = 0 }
  end,
}

local LrPathUtils = {
  child = function(parent, leaf)
    if leaf == nil then
      return parent
    end
    if leaf:sub(1, 1) == '/' or leaf:match('^[A-Za-z]:[/\\]') then
      return leaf
    end
    if parent == nil or parent == '' then
      return leaf
    end
    if parent:sub(-1) == '/' or parent:sub(-1) == '\\' then
      return parent .. leaf
    end
    return parent .. '/' .. leaf
  end,
  leafName = leafOf,
  parent = function(path)
    if type(path) ~= 'string' then
      return nil
    end
    return path:match('^(.*)[/\\][^/\\]+$')
  end,
  getStandardFilePath = function(what)
    if what == 'home' then
      return homePathValue
    end
    return HOME_ROOT
  end,
}

local LrFileUtils = {
  exists = function(path)
    if dirs[path] then
      return 'directory'
    elseif files[path] ~= nil then
      return 'file'
    end
    return false
  end,
  -- Returns whether there was no error, and whether a folder was made.
  createAllDirectories = function(path)
    local existed = dirs[path]
    addDir(path)
    return true, not existed
  end,
  createDirectory = function(path)
    addDir(path)
    return true
  end,
  readFile = function(path)
    return files[path]
  end,
  directoryEntries = function(directory)
    local names = {}
    local prefix = directory .. '/'
    local function collect(path)
      if path:sub(1, #prefix) == prefix and path ~= directory then
        local rest = path:sub(#prefix + 1)
        if not rest:find('/') then
          names[#names + 1] = rest
        end
      end
    end
    for path in pairs(files) do
      collect(path)
    end
    for path in pairs(dirs) do
      collect(path)
    end
    table.sort(names)
    local index = 0
    return function()
      index = index + 1
      return names[index]
    end
  end,
  move = function(source, dest)
    if files[source] == nil and not dirs[source] then
      return false, 'source is missing'
    end
    files[dest] = files[source]
    dirs[dest] = dirs[source]
    files[source] = nil
    dirs[source] = nil
    return true
  end,
  delete = function(path)
    files[path] = nil
    dirs[path] = nil
    return true
  end,
  isEmptyDirectory = function(path)
    local prefix = path .. '/'
    for candidate in pairs(files) do
      if candidate:sub(1, #prefix) == prefix then
        return false
      end
    end
    for candidate in pairs(dirs) do
      if candidate ~= path and candidate:sub(1, #prefix) == prefix then
        return false
      end
    end
    return true
  end,
  fileAttributes = function(path)
    return { fileModificationDate = os.time() - 978307200 }
  end,
  chooseUniqueFileName = function(path)
    return path
  end,
}

--- Lightroom: views, dialogs, tasks -------------------------------------------------

-- Every text the plug-in shows is recorded with the screen the test says it
-- is on and a zone: "normal" is what a photographer reads, "details" is the
-- copyable box behind the Details button, "troubleshooting" is the
-- Troubleshooting part of the Plug-in Manager.
local function record(zone, text)
  if type(text) ~= 'string' or text == '' then
    return
  end
  local entry = { screen = currentScreen, zone = zoneOverride or zone, text = text }
  shown[#shown + 1] = entry
  allShown[#allShown + 1] = entry
end

local function resolve(value, props)
  if type(value) == 'table' and value.__bind then
    return props and props[value.__bind]
  end
  return value
end

local function newProps()
  local data, observers = {}, {}
  local proxy = {}
  local function addObserver(self, key, func)
    observers[key] = observers[key] or {}
    observers[key][#observers[key] + 1] = func
  end
  setmetatable(proxy, {
    __index = function(_, key)
      if key == 'addObserver' then
        return addObserver
      end
      return data[key]
    end,
    __newindex = function(_, key, value)
      local before = data[key]
      data[key] = value
      if before ~= value then
        for _, func in ipairs(observers[key] or {}) do
          func(proxy, key, value)
        end
      end
    end,
  })
  return proxy
end

local lastProps

local function walk(node, props, func)
  if type(node) ~= 'table' then
    return
  end
  if node.kind then
    func(node)
    for _, child in ipairs(node.spec) do
      walk(child, props, func)
    end
  else
    for _, child in ipairs(node) do
      walk(child, props, func)
    end
  end
end

-- The texts of a view tree, as the photographer sees them now.
local function viewTexts(node, props)
  local texts = {}
  walk(node, props, function(item)
    local spec = item.spec
    if resolve(spec.visible, props) == false then
      return
    end
    for _, field in ipairs({ 'title', 'value', 'tooltip' }) do
      local text = resolve(spec[field], props)
      if type(text) == 'string' and text ~= '' then
        texts[#texts + 1] = text
      end
    end
  end)
  return texts
end

local LrViewFactory = setmetatable({
  control_spacing = function() return 5 end,
  label_spacing = function() return 5 end,
}, {
  __index = function(_, kind)
    return function(_, spec)
      return { kind = kind, spec = spec or {} }
    end
  end,
})

local LrView = {
  osFactory = function()
    return LrViewFactory
  end,
  bind = function(key)
    return { __bind = key }
  end,
}

local LrBinding = {
  makePropertyTable = function(context)
    lastProps = newProps()
    return lastProps
  end,
}

local function modalZone(spec)
  if spec.title == 'Details' then
    return 'details'
  end
  return 'normal'
end

local function isVerb(text)
  return type(text) == 'string' and text ~= '< exclude >'
end

local LrDialogs = {
  message = function(title, text, style)
    mayYield()
    dialogs[#dialogs + 1] = { kind = 'message', title = title, text = text, style = style }
    record('normal', text)
  end,
  confirm = function(title, text, actionVerb, cancelVerb, otherVerb)
    mayYield()
    local answer = table.remove(confirmAnswers, 1) or 'ok'
    if confirmHook then
      confirmHook()
    end
    dialogs[#dialogs + 1] = { kind = 'confirm', title = title, text = text,
      actionVerb = actionVerb, cancelVerb = cancelVerb, answer = answer }
    record('normal', title)
    record('normal', text)
    record('normal', actionVerb)
    record('normal', cancelVerb)
    return answer
  end,
  presentModalDialog = function(spec)
    mayYield()
    local answer = table.remove(modalAnswers, 1) or 'ok'
    dialogs[#dialogs + 1] = { kind = 'modal', title = spec.title, spec = spec, answer = answer,
      actionVerb = spec.actionVerb, otherVerb = spec.otherVerb }
    local zone = modalZone(spec)
    for _, text in ipairs(viewTexts(spec.contents, nil)) do
      record(zone, text)
    end
    if isVerb(spec.actionVerb) then
      record('normal', spec.actionVerb)
    end
    if isVerb(spec.otherVerb) then
      record('normal', spec.otherVerb)
    end
    return answer
  end,
  presentFloatingDialog = function(plugin, spec)
    mayYield()
    local window = { spec = spec, props = lastProps, closed = false, task = currentTask }
    windows[#windows + 1] = window
    dialogs[#dialogs + 1] = { kind = 'window', spec = spec }
    if currentTask then
      currentTask.blocked = window
    end
    while not window.closed do
      coroutine.yield()
    end
    if currentTask then
      currentTask.blocked = nil
    end
  end,
  showBezel = function(text, seconds)
    bezels[#bezels + 1] = text
    record('normal', text)
  end,
  runOpenPanel = function(spec)
    mayYield()
    return openPanelResult
  end,
}

local LrProgressScope = function(spec)
  local scope = { _title = spec and spec.title or '', _checks = 0, _captions = {},
    _portions = {}, _done = false }
  progressScopes[#progressScopes + 1] = scope
  scope._index = #progressScopes
  record('normal', scope._title)
  function scope:isCanceled()
    self._checks = self._checks + 1
    if cancelAtCheck and self._checks >= cancelAtCheck
      and (cancelTitle == nil or self._title == cancelTitle)
      and (cancelScopeIndex == nil or self._index == cancelScopeIndex) then
      return true
    end
    return false
  end
  function scope:setPortionComplete(done, total)
    self._portions[#self._portions + 1] = { done, total }
  end
  function scope:setCaption(text)
    self._captions[#self._captions + 1] = text
    record('normal', text)
  end
  function scope:setIndeterminate()
  end
  function scope:done()
    self._done = true
  end
  return scope
end

--- The task scheduler ---------------------------------------------------------------

local function newTask(func, name)
  local task = { co = coroutine.create(func), name = name or '', dead = false }
  tasks[#tasks + 1] = task
  return task
end

local function stepTask(task)
  local outer = currentTask
  currentTask = task
  task.running = true
  local ok, problem = coroutine.resume(task.co)
  task.running = false
  currentTask = outer
  if not ok then
    task.dead = true
    taskErrors[#taskErrors + 1] = tostring(problem)
  elseif coroutine.status(task.co) == 'dead' then
    task.dead = true
  end
end

-- Runs every task that can run until none can. Time does not move.
local function drain()
  local rounds = 0
  while true do
    local ran = false
    local snapshot = {}
    for index, task in ipairs(tasks) do
      snapshot[index] = task
    end
    for _, task in ipairs(snapshot) do
      if not task.dead and not task.blocked and not task.running
        and (not task.wake or task.wake <= clockNow) then
        task.wake = nil
        stepTask(task)
        ran = true
      end
    end
    rounds = rounds + 1
    if rounds > 100000 then
      error('the scheduler did not settle (a task never waits)')
    end
    if not ran then
      return
    end
  end
end

-- Moves the clock on, a step at a time, running what wakes.
local function advance(seconds, step)
  local target = clockNow + seconds
  step = step or 0.25
  drain()
  while clockNow < target do
    clockNow = math.min(clockNow + step, target)
    drain()
  end
end

-- Runs until the actions are over. Time moves on by itself while a task
-- sleeps; the window's own refresh loop does not count as work.
local function settle(limitSeconds)
  local limit = clockNow + (limitSeconds or 400)
  drain()
  while true do
    local nextWake = nil
    for _, task in ipairs(tasks) do
      if not task.dead and not task.blocked and task.wake and task.name ~= 'Conrod window' then
        if not nextWake or task.wake < nextWake then
          nextWake = task.wake
        end
      end
    end
    if not nextWake then
      return
    end
    if nextWake > limit then
      error('a task still waits after ' .. tostring(limitSeconds or 400) .. ' seconds')
    end
    clockNow = math.max(clockNow, nextWake)
    drain()
  end
end

-- A running Conrod, as the tests see it: it takes a results request that
-- waits in in\ (as the real one does, into in\.taken) and writes fresh results
-- into out\, the same as the newest it already holds, made just now. A test
-- that wants Conrod silent sets answerRequests = false.
local function conrodAnswers()
  local inbox = bridgeDir('in') .. '/'
  local asked = {}
  for path, text in pairs(files) do
    local leaf = path:sub(#inbox + 1)
    if path:sub(1, #inbox) == inbox and not leaf:find('/') and leaf:match('^results%-') then
      files[inbox .. '.taken/' .. leaf] = text
      files[path] = nil
      asked[#asked + 1] = leaf
    end
  end
  table.sort(asked)
  local outbox = bridgeDir('out') .. '/'
  for _, leaf in ipairs(asked) do
    local request = TestJson.decode(files[inbox .. '.taken/' .. leaf])
    local job = type(request) == 'table' and request.job_id or nil
    if not (job and silentAlbums[job]) then
      local newest, newestAt, ofJob, ofJobAt
      for path, text in pairs(files) do
        if path:sub(1, #outbox) == outbox and path:match('%.json$') then
          local data = TestJson.decode(text)
          if type(data) == 'table' and data.direction == 'to-lightroom' and data.kind == nil
            and type(data.created_at) == 'string' then
            if not newestAt or data.created_at > newestAt then
              newest, newestAt = data, data.created_at
            end
            if job and data.album and data.album.job_id == job
              and (not ofJobAt or data.created_at > ofJobAt) then
              ofJob, ofJobAt = data, data.created_at
            end
          end
        end
      end
      local answer = ofJob or newest
      if answer then
        answeredCount = answeredCount + 1
        answer.created_at = os.date('!%Y-%m-%dT%H:%M:%SZ', os.time())
        files[outbox .. 'fresh-' .. answeredCount .. '.json'] = TestJson.encode(answer)
      end
    end
  end
end

local LrTasksStub = {
  startAsyncTask = function(func, name)
    newTask(func, name)
  end,
  pcall = taskPcall,
  yield = function()
    yieldCalls = yieldCalls + 1
    mayYield()
  end,
  sleep = function(seconds)
    sleepCount = sleepCount + 1
    sleptTotal = sleptTotal + seconds
    if answerRequests then
      conrodAnswers()
    end
    if sleepHook then
      sleepHook(sleepCount, sleptTotal)
    end
    if currentTask then
      currentTask.wake = clockNow + seconds
      coroutine.yield()
    end
  end,
  execute = function(command)
    executed[#executed + 1] = command
    return executeCode
  end,
}

local stubs
stubs = {
  LrApplication = LrApplication,
  LrBinding = LrBinding,
  LrDate = {
    currentTime = function()
      return clockNow
    end,
  },
  LrDialogs = LrDialogs,
  LrFileUtils = LrFileUtils,
  LrFunctionContext = {
    callWithContext = function(name, func)
      func({})
    end,
  },
  LrPathUtils = LrPathUtils,
  LrPrefs = {
    prefsForPlugin = function()
      return prefsStore
    end,
  },
  LrProgressScope = LrProgressScope,
  LrShell = {
    revealInShell = function(path)
      revealed[#revealed + 1] = path
    end,
  },
  LrTasks = LrTasksStub,
  LrView = LrView,
}

_G.import = function(name)
  local module = stubs[name]
  if module == nil then
    error('no stub for module ' .. tostring(name))
  end
  return module
end
_G._PLUGIN = { path = pluginDir }

--- Helpers ----------------------------------------------------------------------

local total, failures = 0, 0

local function test(name, func)
  total = total + 1
  resetScenario()
  currentScreen = 'Unsorted'
  local ok, problem = pcall(func)
  if ok then
    print('PASS  ' .. name)
  else
    failures = failures + 1
    print('FAIL  ' .. name .. ': ' .. tostring(problem))
  end
end

local function check(condition, message)
  if not condition then
    error(message or 'check failed', 2)
  end
end

local function eq(actual, expected, message)
  if actual ~= expected then
    error(string.format('%s: expected %s, got %s',
      message or 'value', tostring(expected), tostring(actual)), 2)
  end
end

local function textOf(zone)
  local parts = {}
  for _, entry in ipairs(shown) do
    if entry.zone == zone then
      parts[#parts + 1] = entry.text
    end
  end
  return table.concat(parts, '\n')
end

local function allDialogText()
  return textOf('normal')
end

local function contains(needle, message)
  local text = allDialogText()
  check(text:find(needle, 1, true) ~= nil,
    (message or 'shown text') .. ' should contain: ' .. needle
      .. '\n--- shown text ---\n' .. text)
end

local function lacks(needle, message)
  local text = allDialogText()
  check(text:find(needle, 1, true) == nil,
    (message or 'shown text') .. ' should not contain: ' .. needle
      .. '\n--- shown text ---\n' .. text)
end

local function detailsContain(needle, message)
  local text = textOf('details')
  check(text:find(needle, 1, true) ~= nil,
    (message or 'details') .. ' should contain: ' .. needle
      .. '\n--- details ---\n' .. text)
end

local function noTaskErrors()
  if #taskErrors > 0 then
    error('a task raised: ' .. taskErrors[1], 2)
  end
end

local function iso(offset)
  return os.date('!%Y-%m-%dT%H:%M:%SZ', os.time() + (offset or 0))
end

local function allWrites(photo)
  local parts = {}
  for _, entry in ipairs(photo._setLog) do
    parts[#parts + 1] = entry.key .. '=' .. tostring(entry.value)
  end
  return table.concat(parts, ',')
end

--- Running the plug-in ----------------------------------------------------------

local function run(func)
  inLrEnv(func)
  inLrEnv(settle)
  noTaskErrors()
end

-- Presses a Plug-in Extras menu item: the menu file is loaded fresh, as
-- Lightroom does on every use.
local function runMenu(file, screen)
  currentScreen = screen or file
  run(function()
    local chunk, problem = loadfile(pluginDir .. '/' .. file)
    assert(chunk, problem)
    chunk()
  end)
end

local function viewNodes(window)
  local nodes = {}
  walk(window.spec.contents, window.props, function(node) nodes[#nodes + 1] = node end)
  return nodes
end

local function titleOf(node, props)
  return resolve(node.spec.title, props)
end

local function findControl(window, kind, title)
  for _, node in ipairs(viewNodes(window)) do
    if node.kind == kind and titleOf(node, window.props) == title then
      return node
    end
  end
  return nil
end

local function enabled(window, title)
  local node = findControl(window, 'push_button', title)
  check(node, 'no button called ' .. title)
  return resolve(node.spec.enabled, window.props) ~= false
end

-- Presses a button the way Lightroom does: nothing happens when it is off.
local function click(window, title)
  local node = findControl(window, 'push_button', title)
  check(node, 'no button called ' .. title)
  if resolve(node.spec.enabled, window.props) == false then
    return false
  end
  currentScreen = title
  run(function() node.spec.action() end)
  return true
end

local function tick(window, title, value)
  local node = findControl(window, 'checkbox', title)
  check(node, 'no tick called ' .. title)
  window.props[node.spec.value.__bind] = value
end

local function snapshot(window, screen)
  currentScreen = screen or currentScreen
  local texts = viewTexts(window.spec.contents, window.props)
  for _, text in ipairs(texts) do
    record('normal', text)
  end
  return texts
end

local function closeWindow(window)
  window.closed = true
  if window.task then
    window.task.blocked = nil
  end
  run(function() advance(1) end)
end

local function openWindow(screen)
  runMenu('MenuWindow.lua', screen or 'The window')
  local window = windows[#windows]
  check(window, 'the window did not open; shown:\n' .. allDialogText())
  return window
end

--- Scenario building --------------------------------------------------------------

local FOLDER = 'D:\\Photos\\Race'
local EXE = 'C:\\Program Files\\Conrod\\conrod.exe'

local function racePath(index, folder)
  return string.format('%s\\IMG_%04d.CR3', folder or FOLDER, index)
end

local function racePhotos(count, opts)
  local photos, entries = {}, {}
  for index = 1, count do
    photos[index] = makePhoto(racePath(index), opts)
    entries[index] = { path = racePath(index) }
  end
  return photos, entries
end

local function installConrod(opts)
  opts = opts or {}
  local exe = opts.exe or EXE
  if opts.noFile ~= true then
    files[exe] = 'program'
  end
  local app = {
    format = 'conrod.app', version = 1, exe = exe,
    app_version = opts.appVersion or '2.0.0',
    bridge_version = opts.bridge == nil and 2 or opts.bridge,
  }
  if opts.bridge == false then
    app.bridge_version = nil
  end
  files[bridgeDir('app.json')] = TestJson.encode(app)
end

local function album(state, extra)
  local entry = {
    id = 12, label = 'Race', root = FOLDER, state = state,
    photos = 40, done = state == 'done' and 40 or 10, results_at = TestJson.null,
  }
  for key, value in pairs(extra or {}) do
    entry[key] = value
  end
  return entry
end

local function writeStatus(albums, age)
  local list = TestJson.array()
  for index, entry in ipairs(albums) do
    list[index] = entry
  end
  files[bridgeDir('status') .. '/albums.json'] = TestJson.encode({
    format = 'conrod.lightroom.status', version = 1,
    written_at = iso(-(age or 3)), albums = list,
  })
end

local function setup(photos, presetSpecs, opts)
  opts = opts or {}
  resetScenario()
  currentScreen = opts.screen or 'Unsorted'
  local catalog = makeCatalog(photos)
  currentCatalog = catalog
  local folders, presets = buildPresetFolders(presetSpecs)
  currentFolders = folders
  local view = opts.view or 'folder'
  if view == 'folder' then
    catalog._activeSources = { folderSource(FOLDER, photos, opts.subPhotos) }
  elseif view == 'collection' then
    catalog._activeSources = { collectionSource('Race picks', photos) }
  elseif view == 'library' then
    catalog._activeSources = { 'entire_library' }
  elseif view == 'several' then
    catalog._activeSources = { folderSource(FOLDER, photos), folderSource('D:\\Photos\\Other', {}) }
  elseif view == 'other' then
    catalog._activeSources = { 'recent_imports' }
  else
    catalog._activeSources = {}
  end
  catalog._filmstrip = photos
  if opts.conrod ~= false then
    installConrod(opts.app)
  end
  if opts.state then
    writeStatus({ album(opts.state, opts.albumExtra) }, opts.age)
  end
  return catalog, presets
end

local function writeOut(name, text)
  files[bridgeDir('out') .. '/' .. name] = text
end

local function inOut(name)
  return files[bridgeDir('out') .. '/' .. name] ~= nil
end

local function inDone(base)
  return anyFileIn(bridgeDir('done'), base .. '.', '.done') ~= nil
end

local function inFailed(base)
  return anyFileIn(bridgeDir('failed'), base .. '.', '.failed') ~= nil
end

local function requestsWritten(prefix)
  local found = {}
  local directory = bridgeDir('in') .. '/'
  for path, text in pairs(files) do
    local leaf = path:sub(#directory + 1)
    local taken = leaf:sub(1, 7) == '.taken/'
    if taken then
      leaf = leaf:sub(8)
    end
    if path:sub(1, #directory) == directory and not leaf:find('/')
      and leaf:sub(1, #prefix) == prefix then
      found[#found + 1] = { path = path, data = TestJson.decode(text), text = text }
    end
  end
  return found
end

local function resultsPackage(opts)
  opts = opts or {}
  local package = {
    format = 'conrod.lightroom.bridge', version = 1, direction = 'to-lightroom',
    album = { label = opts.label or 'Race' },
    created_at = opts.created or iso(-60),
    producer = { app = 'conrod', version = 'test' },
    photos = opts.photos or {},
  }
  if opts.root ~= false then
    package.album.root = opts.root or FOLDER
  end
  if opts.collection then
    package.collection = opts.collection
  end
  if opts.jobId then
    package.album.job_id = opts.jobId
  end
  if opts.aliases then
    package.album.aliases = opts.aliases
  end
  if opts.version then
    package.version = opts.version
  end
  if opts.kind ~= nil then
    package.kind = opts.kind
  end
  return TestJson.encode(package)
end

local TRACK = { name = 'Track Warm', group = 'Racing', uuid = 'uuid-track-1',
  file = 'D:\\Presets\\Track Warm.xmp' }

local function trackSpecs()
  return { TRACK }
end

local function presetPackage(opts)
  opts = opts or {}
  local preset = opts.preset or TRACK
  return TestJson.encode({
    format = 'conrod.lightroom.bridge', version = opts.version or 2,
    kind = opts.kind == nil and 'preset' or opts.kind,
    direction = 'to-lightroom',
    album = { label = 'Race', root = opts.root or FOLDER, aliases = opts.aliases, job_id = opts.jobId },
    created_at = opts.created or iso(-60),
    producer = { app = 'conrod', version = 'test' },
    preset = {
      name = preset.name,
      group = preset.group == nil and TestJson.null or preset.group,
      uuid = preset.uuid == nil and TestJson.null or preset.uuid,
      file = preset.file or TestJson.null,
    },
    include_edited = opts.includeEdited,
    photos = opts.photos or {},
  })
end

local function pluginFiles()
  local names = {}
  local pipe = io.popen('ls "' .. pluginDir .. '"')
  for line in pipe:lines() do
    if line:match('%.lua$') then
      names[#names + 1] = line
    end
  end
  pipe:close()
  table.sort(names)
  return names
end

local function useModule(name)
  local module
  inLrEnv(function()
    local chunk, problem = loadfile(pluginDir .. '/Loader.lua')
    assert(chunk, problem)
    local Loader = chunk()
    module = Loader.use(name)
  end)
  return module
end

--- Tests: loading and the menu ---------------------------------------------------------

local MENU = {
  { 'Open the Conrod window', 'MenuWindow.lua', 'window' },
  { 'Cull in Conrod', 'MenuCull.lua', 'cull' },
  { 'Get results from Conrod', 'MenuGetResults.lua', 'results' },
  { 'Apply a preset from Conrod', 'MenuApplyPreset.lua', 'preset' },
  { 'Show this photo in Conrod', 'MenuShowPhoto.lua', 'show' },
  { 'Send my stars and flags to Conrod', 'MenuSendMarks.lua', 'send' },
}

test('every plug-in file loads in the Lightroom environment', function()
  local names = pluginFiles()
  check(#names >= 20, 'found the plug-in files, got ' .. #names)
  setup({}, trackSpecs())
  local skip = { ['Info.lua'] = true, ['Metadata.lua'] = true, ['Selftest.lua'] = true, ['PluginInfo.lua'] = true }
  for _, name in ipairs(names) do
    local chunk, problem = loadfile(pluginDir .. '/' .. name)
    check(chunk, name .. ' does not compile: ' .. tostring(problem))
    if not name:match('^Menu') and not skip[name] and name ~= 'Loader.lua' then
      local module = useModule(name:gsub('%.lua$', ''))
      check(type(module) == 'table', name .. ' returns no module')
    end
  end
  for _, name in ipairs({ 'Info.lua', 'Metadata.lua', 'PluginInfo.lua' }) do
    local ok, problem = pcall(inLrEnv, function() return dofile(pluginDir .. '/' .. name) end)
    check(ok, name .. ' fails to load: ' .. tostring(problem))
  end
end)

test('no plug-in file mentions a function Lightroom does not have', function()
  local banned = { 'os%.getenv', 'os%.difftime', 'os%.exit', 'os%.rename',
    'os%.remove', 'os%.execute', 'setfenv', '[^%w_%.:]print%s*%(' }
  for _, name in ipairs(pluginFiles()) do
    local handle = io.open(pluginDir .. '/' .. name, 'rb')
    local code = handle:read('*a')
    handle:close()
    code = code:gsub('%-%-[^\n]*', '')
    for _, pattern in ipairs(banned) do
      check(not code:find(pattern), name .. ' uses ' .. pattern)
    end
  end
end)

test('the manifest asks for SDK 6 and lists the six menu items in order', function()
  local info = dofile(pluginDir .. '/Info.lua')
  eq(info.LrSdkMinimumVersion, 6.0, 'minimum SDK')
  eq(info.LrPluginInfoProvider, 'PluginInfo.lua', 'info provider')
  eq(info.LrMetadataProvider, 'Metadata.lua', 'metadata provider')
  local meta = dofile(pluginDir .. '/Metadata.lua')
  eq(meta.schemaVersion, 1, 'metadata schema version')
  local fieldIds = {}
  for _, field in ipairs(meta.metadataFieldsForPhotos) do
    fieldIds[field.id] = field
    eq(field.dataType, 'string', field.id .. ' dataType')
    eq(field.searchable, true, field.id .. ' searchable')
    eq(field.browsable, true, field.id .. ' browsable')
  end
  for _, id in ipairs({ 'conrodNumber', 'conrodDriver', 'conrodTeam', 'conrodBurst' }) do
    check(fieldIds[id] ~= nil, 'metadata field ' .. id .. ' declared')
  end
  eq(#info.LrLibraryMenuItems, #MENU, 'menu length')
  for index, item in ipairs(MENU) do
    eq(info.LrLibraryMenuItems[index].title, item[1], 'menu title ' .. index)
    eq(info.LrLibraryMenuItems[index].file, item[2], 'menu file ' .. index)
    check(io.open(pluginDir .. '/' .. item[2], 'rb'), item[2] .. ' exists')
  end
  for _, old in ipairs({ 'MenuShowPending.lua', 'MenuApplyVerdicts.lua', 'MenuSendFlags.lua',
    'ConrodBridge.lua' }) do
    check(not io.open(pluginDir .. '/' .. old, 'rb'), old .. ' is gone')
  end
end)

test('menu names are the same words as the buttons and the manifest', function()
  setup({}, trackSpecs())
  local Text = useModule('Text')
  local info = dofile(pluginDir .. '/Info.lua')
  eq(info.LrLibraryMenuItems[1].title, Text.name.windowItem, 'window item')
  eq(info.LrLibraryMenuItems[2].title, Text.name.cull, 'cull item is the button name')
  eq(info.LrLibraryMenuItems[3].title, Text.name.resultsItem, 'results item')
  eq(info.LrLibraryMenuItems[4].title, Text.name.presetItem, 'preset item')
  eq(info.LrLibraryMenuItems[5].title, Text.name.show, 'show item is the button name')
  eq(info.LrLibraryMenuItems[6].title, Text.name.send, 'send item')
  check(Text.name.resultsItem:find(Text.name.results, 1, true), 'item contains the button name')
  check(Text.name.presetItem:find(Text.name.preset, 1, true), 'item contains the button name')
end)

test('each menu file starts its own action', function()
  for _, item in ipairs(MENU) do
    local handle = io.open(pluginDir .. '/' .. item[2], 'rb')
    local code = handle:read('*a')
    handle:close()
    check(code:find("Loader.run('" .. item[3] .. "')", 1, true), item[2] .. ' runs ' .. item[3])
  end
end)

test('a file that cannot load is named, with the real cause, behind Details', function()
  local copy = (os.getenv('TMPDIR') or '/tmp') .. '/conrod-broken-plugin'
  os.execute('rm -rf ' .. copy .. ' && cp -r "' .. pluginDir .. '" ' .. copy)
  local handle = io.open(copy .. '/Paths.lua', 'ab')
  handle:write('\nthis is not lua (\n')
  handle:close()
  setup({}, trackSpecs())
  local saved = _G._PLUGIN
  _G._PLUGIN = { path = copy }
  modalAnswers = { 'other' }
  local ok, problem = pcall(function()
    inLrEnv(function()
      local chunk = assert(loadfile(copy .. '/MenuCull.lua'))
      chunk()
    end)
    inLrEnv(settle)
  end)
  _G._PLUGIN = saved
  check(ok, tostring(problem))
  contains('Conrod could not start', 'plain sentence')
  lacks('Paths.lua', 'no file name in the sentence')
  detailsContain('Paths.lua could not be loaded', 'file named in Details')
  detailsContain("expected near 'this'", 'the real cause in Details')
  os.execute('rm -rf ' .. copy)
end)

--- Tests: the window -----------------------------------------------------------------

local BUTTONS = { 'Cull in Conrod', 'Get results', 'Apply a preset', 'Show this photo in Conrod' }

local function buttonStates(window)
  local states = {}
  for _, title in ipairs(BUTTONS) do
    states[title] = enabled(window, title)
  end
  return states
end

local function windowCase(name, opts, expect)
  test('the window says so when ' .. name, function()
    local photos = racePhotos(3)
    setup(photos, trackSpecs(), opts.setup or {})
    if opts.before then
      opts.before(currentCatalog, photos)
    end
    local window = openWindow('The window: ' .. name)
    snapshot(window, 'The window: ' .. name)
    local props = window.props
    if expect.folder then
      eq(props.folderLine, expect.folder, 'folder line')
    end
    eq(props.stateLine, expect.state, 'state line')
    eq(props.nextLine, expect.next, 'next step')
    local states = buttonStates(window)
    for _, title in ipairs(BUTTONS) do
      eq(states[title], expect.can[title] == true, 'button ' .. title)
    end
    if expect.hint == '' then
      eq(props.hintLine, '', 'no extra line')
    elseif expect.hint then
      check(props.hintLine:find(expect.hint, 1, true),
        'hint should say: ' .. expect.hint .. ' but says: ' .. props.hintLine)
    end
    for key, text in pairs(expect.tip or {}) do
      check(props[key]:find(text, 1, true), key .. ' should say: ' .. text .. ' but says: ' .. props[key])
    end
    closeWindow(window)
  end)
end

local ALL_OFF = {}
local CULL_ONLY = { ['Cull in Conrod'] = true }

windowCase('no folder or collection is open', { setup = { view = 'none', state = 'done' } }, {
  folder = 'No folder or collection is open.',
  state = 'Open a folder or a collection to start.',
  next = '',
  can = ALL_OFF, hint = '',
  tip = { tipCull = 'Open a folder or a collection to use Conrod.', tipShow = 'Select a photo first.' } })

windowCase('the whole library is open', { setup = { view = 'library', state = 'done' } }, {
  folder = 'The whole library is open.',
  state = 'Open a folder or a collection to start.',
  next = '', can = ALL_OFF })

windowCase('more than one folder is open', { setup = { view = 'several', state = 'done' } }, {
  folder = 'More than one folder or collection is open.',
  state = 'Open a folder or a collection to start.',
  next = '', can = ALL_OFF })

windowCase('Conrod is not on this computer', { setup = { conrod = false } }, {
  folder = 'Folder: Race',
  state = 'Conrod was not found on this computer.',
  next = 'Open Conrod once, then try again.',
  can = ALL_OFF, hint = '',
  tip = { tipCull = 'Open Conrod once, then try again.', tipPreset = 'No preset from Conrod is waiting for this folder.' } })

windowCase('Conrod has said nothing yet', {}, {
  folder = 'Folder: Race',
  state = 'Conrod has not told Lightroom anything yet.',
  next = 'Open Conrod once, then try again.',
  can = CULL_ONLY, hint = '',
  tip = { tipResults = 'Conrod has not said anything about this folder yet.' } })

windowCase('Conrod is too old for this', { setup = { app = { bridge = false }, state = 'done' } }, {
  state = 'Conrod has finished. The results are ready.',
  next = 'Next: press Get results.',
  can = ALL_OFF, hint = 'Conrod needs an update' })

windowCase('the news from Conrod is too old', { setup = { state = 'done', age = 3 * 86400 } }, {
  state = 'The last news from Conrod is 3 days ago. It may be out of date.',
  next = 'Open Conrod so it can say how things are now.',
  can = CULL_ONLY, hint = '', tip = { tipResults = 'too old' } })

windowCase('the news from Conrod cannot be read', {
  before = function()
    files[bridgeDir('status') .. '/albums.json'] = '{"format": "something else"}'
  end }, {
  state = 'What Conrod wrote could not be read.',
  next = 'Open Conrod once, then try again.',
  can = CULL_ONLY })

windowCase('the folder is not in Conrod yet', {
  before = function() writeStatus({}) end }, {
  state = 'Not in Conrod yet.',
  next = 'Next: press Cull in Conrod.',
  can = CULL_ONLY, hint = '', tip = { tipResults = 'This folder is not in Conrod yet.' } })

windowCase('the folder is in Conrod and ready to start', { setup = { state = 'indexed' } }, {
  state = 'In Conrod, ready to start.',
  next = 'Next: press Start in Conrod.',
  can = CULL_ONLY, hint = 'Results are ready when Conrod has finished this folder.' })

windowCase('the folder waits its turn in Conrod', { setup = { state = 'queued' } }, {
  state = 'In Conrod, waiting for its turn.',
  next = 'Next: wait for Conrod. This window updates by itself.',
  can = CULL_ONLY })

windowCase('Conrod is working on it', { setup = { state = 'scanning' } }, {
  state = 'Conrod is working: 10 of 40 photos.',
  next = 'Next: wait for Conrod. This window updates by itself.',
  can = CULL_ONLY, hint = '', tip = { tipResults = 'Conrod is still working on this folder.' } })

windowCase('Conrod has finished', { setup = { state = 'done' } }, {
  state = 'Conrod has finished. The results are ready.',
  next = 'Next: press Get results.',
  can = { ['Cull in Conrod'] = true, ['Get results'] = true } })

windowCase('Conrod stopped half way', { setup = { state = 'stopped' } }, {
  state = 'Conrod stopped at 10 of 40 photos.',
  next = 'Next: open Conrod and press Start to carry on.',
  can = CULL_ONLY })

windowCase('Conrod could not finish', { setup = { state = 'error' } }, {
  state = 'Conrod could not finish this folder.',
  next = 'Next: open Conrod to see what went wrong.',
  can = CULL_ONLY })

windowCase('results are waiting and Conrod has finished', {
  setup = { state = 'done' },
  before = function(_, photos)
    local entries = {}
    for index = 1, 4 do
      entries[index] = { path = racePath(index), pick = index <= 2 and 1 or 0 }
    end
    writeOut('race.json', resultsPackage({ photos = entries }))
  end }, {
  state = 'Conrod has finished. 2 keepers are ready.',
  next = 'Next: press Get results.',
  can = { ['Cull in Conrod'] = true, ['Get results'] = true } })

windowCase('one keeper is waiting', {
  setup = { state = 'done' },
  before = function()
    writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  end }, {
  state = 'Conrod has finished. 1 keeper is ready.',
  next = 'Next: press Get results.',
  can = { ['Cull in Conrod'] = true, ['Get results'] = true } })

windowCase('results are waiting but Conrod has not said anything', {
  before = function()
    writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  end }, {
  state = 'Conrod has not told Lightroom anything yet.',
  next = 'Next: press Get results.',
  can = { ['Cull in Conrod'] = true, ['Get results'] = true } })

windowCase('a preset is waiting', {
  setup = { state = 'done' },
  before = function()
    writeOut('preset.json', presetPackage({ photos = { { path = racePath(1) } } }))
  end }, {
  state = 'Conrod has finished. The results are ready.',
  next = 'Next: press Get results.',
  can = { ['Cull in Conrod'] = true, ['Get results'] = true, ['Apply a preset'] = true } })

test('a subfolder takes the state of the album above it', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'scanning' })
  currentCatalog._activeSources = { folderSource(FOLDER .. '\\Day 1', photos) }
  local window = openWindow()
  eq(window.props.folderLine, 'Folder: Day 1', 'folder line')
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'state of the album above')
  closeWindow(window)
end)

test('a collection takes the state of the album that holds its photos', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { view = 'collection' })
  writeStatus({ album('done', { label = 'Race picks', root = 'D:\\Photos' }) })
  local window = openWindow()
  eq(window.props.folderLine, 'Collection: Race picks', 'collection line')
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'state')
  check(not findControl(window, 'checkbox', 'Include subfolders')
    or resolve(findControl(window, 'checkbox', 'Include subfolders').spec.visible,
      window.props) == false, 'no subfolder tick for a collection')
  closeWindow(window)
end)

test('an album that holds none of the photos is not taken because of its name', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { view = 'collection' })
  writeStatus({ album('done', { label = 'Race picks', root = 'D:\\Photos\\Elsewhere' }) })
  local window = openWindow()
  eq(window.props.stateLine, 'Not in Conrod yet.', 'no album holds the photos')
  eq(enabled(window, 'Get results'), false, 'nothing to get')
  closeWindow(window)
end)

test('the window follows the selection and the folder, and reads only every two seconds', function()
  local photos = racePhotos(4)
  local catalog = setup(photos, trackSpecs(), { state = 'indexed' })
  local window = openWindow()
  eq(window.props.selectionLine, 'No photos selected.', 'nothing selected')
  eq(enabled(window, 'Show this photo in Conrod'), false, 'show is off with no selection')
  catalog._selection = { photos[1], photos[2] }
  advance(1)
  eq(window.props.selectionLine, 'No photos selected.', 'not before two seconds')
  advance(1.5)
  eq(window.props.selectionLine, '2 photos selected.', 'two selected')
  eq(window.props.onlySelectedTitle, 'Only the 2 selected photos', 'tick text')
  eq(enabled(window, 'Show this photo in Conrod'), true, 'show is on')
  catalog._selection = { photos[1] }
  advance(2.5)
  eq(window.props.selectionLine, '1 photo selected.', 'one selected')
  eq(window.props.onlySelectedTitle, 'Only the selected photo', 'tick text, one')
  catalog._activeSources = { folderSource('D:\\Photos\\Other', {}) }
  advance(2.5)
  eq(window.props.folderLine, 'Folder: Other', 'follows the folder')
  eq(window.props.stateLine, 'Not in Conrod yet.', 'state of the new folder')
  advance(20)
  local times = catalog._sourceTimes
  for index = 2, #times do
    check(times[index] - times[index - 1] >= 2 - 0.001,
      string.format('reads are %.2f seconds apart', times[index] - times[index - 1]))
  end
  check(#times <= 1 + 29 / 2, 'about one read every two seconds, got ' .. #times)
  snapshot(window)
  closeWindow(window)
end)

test('a closed window stops reading', function()
  local catalog = setup(racePhotos(2), trackSpecs(), { state = 'indexed' })
  local window = openWindow()
  advance(5)
  closeWindow(window)
  local reads = #catalog._sourceTimes
  advance(30)
  eq(#catalog._sourceTimes, reads, 'no reads after closing')
  for _, task in ipairs(tasks) do
    check(task.dead, 'task ' .. task.name .. ' ended')
  end
end)

test('the window does not read photos, even for 5,000', function()
  local photos = racePhotos(5000)
  local catalog = setup(photos, trackSpecs(), { state = 'indexed' })
  local window = openWindow()
  advance(10)
  eq(#batchSizes, 0, 'no photo reads while the window is open')
  eq(directReads, 0, 'no single photo reads')
  eq(catalog._writeCalls, 0, 'nothing written')
  closeWindow(window)
end)

test('a failing read of the view is said plainly and the window stays open', function()
  local catalog = setup(racePhotos(2), trackSpecs(), { state = 'indexed' })
  catalog._sourcesFail = true
  local window = openWindow()
  eq(window.props.folderLine, 'No folder or collection is open.', 'no view')
  closeWindow(window)
end)

test('the ticks are remembered, replace is off at every opening and says what it does', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  local window = openWindow()
  eq(window.props.replace, false, 'replace is off')
  eq(window.props.replaceNote, 'Off: stars, flags and colours you set yourself stay as they are.')
  for _, name in ipairs({ 'Stars', 'Flags', 'Colours', 'Keywords', 'Collection' }) do
    eq(findControl(window, 'checkbox', name) ~= nil, true, name .. ' tick exists')
    eq(window.props[findControl(window, 'checkbox', name).spec.value.__bind], true, name .. ' on')
  end
  tick(window, 'Keywords', false)
  tick(window, 'Replace what I set by hand', true)
  eq(window.props.replaceNote,
    "On: Conrod's stars, flags and colours replace the ones you set yourself.", 'note when on')
  snapshot(window)
  closeWindow(window)
  eq(prefsStore.keywords, false, 'keywords remembered')
  eq(prefsStore.replace, nil, 'replace is never stored')
  window = openWindow()
  eq(window.props.keywords, false, 'keywords still off at the next opening')
  eq(window.props.stars, true, 'stars still on')
  eq(window.props.replace, false, 'replace is off again')
  closeWindow(window)
end)

test('the window cannot be shown by a Lightroom without floating windows', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  local saved = stubs.LrDialogs.presentFloatingDialog
  stubs.LrDialogs.presentFloatingDialog = nil
  runMenu('MenuWindow.lua', 'The window, old Lightroom')
  stubs.LrDialogs.presentFloatingDialog = saved
  contains('This version of Lightroom cannot show the Conrod window.')
  eq(#windows, 0, 'no window')
end)

test('a button is off while another is working, and the window reads again after', function()
  local photos = racePhotos(3)
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  local window = openWindow()
  local reads, offDuring
  confirmHook = function()
    reads = #catalog._sourceTimes
    offDuring = { enabled(window, 'Cull in Conrod'), enabled(window, 'Get results') }
    advance(10)
    eq(#catalog._sourceTimes, reads, 'no reading while a button works')
    eq(window.props.hintLine, 'Working. Please wait.', 'says why')
  end
  click(window, 'Get results')
  eq(offDuring[1], false, 'cull is off meanwhile')
  eq(offDuring[2], false, 'results is off meanwhile')
  check(#catalog._sourceTimes > reads, 'read again afterwards')
  closeWindow(window)
end)

test('with no folder open the window says it once', function()
  setup(racePhotos(2), trackSpecs(), { view = 'none', state = 'done' })
  local window = openWindow()
  local texts = snapshot(window)
  local said = 0
  for _, text in ipairs(texts) do
    if text == 'Open a folder or a collection to start.' or text == 'Choose a folder or a collection in the Library.' then
      said = said + 1
    end
  end
  eq(said, 1, 'one of the two sentences')
  eq(window.props.stateLine, 'Open a folder or a collection to start.', 'the sentence that stays')
  closeWindow(window)
end)

--- Tests: Cull in Conrod, Show this photo, Send my stars and flags ------------------

local COMMAND = '"start "" "C:\\Program Files\\Conrod\\conrod.exe""'

local function onlyRequest(prefix)
  local found = requestsWritten(prefix)
  eq(#found, 1, 'one ' .. prefix .. ' request')
  return found[1].data, found[1].text
end

test('Cull in Conrod sends the folder with the marks already set, then starts Conrod', function()
  local photos = racePhotos(3)
  photos[1]._rating, photos[1]._pick, photos[1]._label = 3, 1, 'green'
  photos[2]._labelCustom = true
  local catalog = setup(photos, trackSpecs(), { state = 'indexed' })
  local window = openWindow()
  check(click(window, 'Cull in Conrod'), 'the button works')
  local request = onlyRequest('import-')
  eq(request.format, 'conrod.lightroom.bridge', 'format')
  eq(request.version, 2, 'version')
  eq(request.direction, 'to-conrod', 'direction')
  eq(request.kind, 'import', 'kind')
  eq(request.source.type, 'folder', 'source')
  eq(request.source.name, 'Race', 'name')
  eq(#request.folders, 1, 'one folder')
  eq(request.folders[1].path, FOLDER, 'folder path')
  eq(request.folders[1].recursive, true, 'with subfolders')
  eq(#request.photos, 1, 'only the photo with marks')
  eq(request.photos[1].path, racePath(1), 'the marked photo')
  eq(request.photos[1].rating, 3, 'stars')
  eq(request.photos[1].pick, 1, 'flag')
  eq(request.photos[1].label, 'green', 'colour')
  eq(executed[1], COMMAND, 'Conrod is started')
  contains('The folder was sent to Conrod. In Conrod, press Start. Come back here and press Get results when it has finished.')
  eq(catalog._writeCalls, 0, 'nothing written to Lightroom')
  closeWindow(window)
end)

test('a folder that Conrod has finished before is not told to press Start', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  runMenu('MenuCull.lua', 'Cull in Conrod, finished album')
  contains('The folder was sent to Conrod, which already has an album of it. If there are new photos, '
    .. 'Conrod asks before it adds them. Come back here and press Get results when you are done there.')
  lacks('press Start')
end)

test('Include subfolders off sends the folder without them, and is remembered', function()
  local photos = racePhotos(2)
  local sub = racePhotos(5)
  local catalog = setup(photos, trackSpecs(), { state = 'indexed', subPhotos = sub })
  local window = openWindow()
  tick(window, 'Include subfolders', false)
  click(window, 'Cull in Conrod')
  local request = onlyRequest('import-')
  eq(request.folders[1].recursive, false, 'no subfolders')
  eq(prefsStore.includeSub, false, 'remembered')
  closeWindow(window)
  window = openWindow()
  eq(window.props.includeSub, false, 'still off at the next opening')
  closeWindow(window)
end)

test('Cull in Conrod sends a collection with the smallest set of folders', function()
  local photos = {
    makePhoto('D:\\Photos\\Race\\IMG_0002.CR3'), makePhoto('D:\\Photos\\Race\\IMG_0001.CR3'),
    makePhoto('D:\\Photos\\Other\\IMG_0009.CR3', { rating = 2 }),
    makePhoto('D:\\Photos\\Race\\IMG_0001.CR3', { virtualCopy = true }),
  }
  setup(photos, trackSpecs(), { view = 'collection' })
  local window = openWindow()
  eq(findControl(window, 'checkbox', 'Include subfolders') == nil
    or resolve(findControl(window, 'checkbox', 'Include subfolders').spec.visible, window.props) == false,
    true, 'no subfolder choice')
  click(window, 'Cull in Conrod')
  local request = onlyRequest('import-')
  eq(request.source.type, 'collection', 'source')
  eq(request.source.name, 'Race picks', 'name')
  eq(#request.folders, 2, 'two folders')
  eq(request.folders[1].path, 'D:\\Photos\\Other', 'folders sorted')
  eq(request.folders[2].path, 'D:\\Photos\\Race', 'second folder')
  eq(request.folders[1].recursive, false, 'exact folders')
  eq(#request.photos, 3, 'each file once, a virtual copy is not a second file')
  eq(request.photos[1].path, 'D:\\Photos\\Other\\IMG_0009.CR3', 'sorted by path')
  eq(request.photos[1].rating, 2, 'marks are carried')
  contains('3 photos sent to Conrod. In Conrod, press Start.')
  closeWindow(window)
end)

test('Only the selected photos sends exactly those', function()
  local photos = racePhotos(5)
  local catalog = setup(photos, trackSpecs(), { state = 'indexed' })
  catalog._selection = { photos[2], photos[4] }
  local window = openWindow()
  eq(window.props.onlySelectedTitle, 'Only the 2 selected photos', 'tick text')
  tick(window, 'Only the 2 selected photos', true)
  click(window, 'Cull in Conrod')
  local request = onlyRequest('import-')
  eq(request.source.type, 'selection', 'source')
  eq(#request.photos, 2, 'two photos')
  eq(request.photos[1].path, racePath(2), 'first')
  eq(request.photos[2].path, racePath(4), 'second')
  contains('2 photos sent to Conrod.')
  closeWindow(window)
end)

test('the menu item with nothing open and nothing selected asks for a folder', function()
  setup(racePhotos(2), trackSpecs(), { view = 'none' })
  runMenu('MenuCull.lua', 'Cull in Conrod, nothing open')
  contains('Open a folder or a collection first, or select some photos.')
  eq(#requestsWritten('import-'), 0, 'nothing sent')
  eq(#executed, 0, 'Conrod not started')
end)

test('the menu item with photos selected and no folder sends the selection', function()
  local photos = racePhotos(3)
  local catalog = setup(photos, trackSpecs(), { view = 'library' })
  catalog._selection = { photos[3] }
  runMenu('MenuCull.lua', 'Cull in Conrod, selection only')
  local request = onlyRequest('import-')
  eq(request.source.type, 'selection', 'selection')
  eq(#request.photos, 1, 'one photo')
  contains('1 photo sent to Conrod.')
end)

test('the menu item with several folders open asks for one', function()
  setup(racePhotos(2), trackSpecs(), { view = 'several' })
  runMenu('MenuCull.lua', 'Cull in Conrod, several')
  contains('More than one folder is open.')
  eq(#requestsWritten('import-'), 0, 'nothing sent')
end)

test('Cull in Conrod is off, with a reason, when Conrod cannot be reached', function()
  local cases = {
    { setup = { conrod = false }, reason = 'Open Conrod once, then try again.',
      menu = 'Conrod was not found on this computer. Open Conrod once, then try again.' },
    { setup = { app = { bridge = false } }, reason = 'Conrod needs an update',
      menu = 'Conrod needs an update before it can work with Lightroom like this. Update Conrod, then try again.' },
    { setup = { app = { bridge = 1 } }, reason = 'Conrod needs an update',
      menu = 'Conrod needs an update' },
    { setup = { app = { noFile = true } }, reason = 'Open Conrod once',
      menu = 'Conrod was not found' },
  }
  for _, case in ipairs(cases) do
    setup(racePhotos(2), trackSpecs(), case.setup)
    local window = openWindow()
    eq(enabled(window, 'Cull in Conrod'), false, 'button off')
    check(window.props.tipCull:find(case.reason, 1, true), 'tooltip: ' .. window.props.tipCull)
    check(not click(window, 'Cull in Conrod'), 'nothing happens when it is pressed')
    closeWindow(window)
    runMenu('MenuCull.lua', 'Cull in Conrod, Conrod unusable')
    contains(case.menu, 'menu item')
    eq(#requestsWritten('import-'), 0, 'nothing sent')
    eq(#executed, 0, 'Conrod not started')
  end
end)

test('Conrod that cannot be started: the request is kept and the cause is behind Details', function()
  setup(racePhotos(2), trackSpecs(), { state = 'indexed' })
  executeCode = 1
  modalAnswers = { 'other' }
  runMenu('MenuCull.lua', 'Cull in Conrod, cannot start')
  contains('Conrod could not be started. Your request is saved. Open Conrod yourself and it will pick it up.')
  lacks('conrod.exe', 'no program name in the sentence')
  detailsContain('returned 1', 'the cause')
  eq(#requestsWritten('import-'), 1, 'request kept')
end)

test('a request that cannot be written says nothing was sent and does not start Conrod', function()
  setup(racePhotos(2), trackSpecs(), { state = 'indexed' })
  ioFailWrites = true
  modalAnswers = { 'other' }
  runMenu('MenuCull.lua', 'Cull in Conrod, cannot send')
  contains('Conrod could not be reached. Nothing was sent.')
  detailsContain('Permission denied', 'the cause')
  eq(#executed, 0, 'Conrod not started')
end)

test('an unknown home folder is said plainly and nothing is done', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  homePathValue = nil
  for _, item in ipairs({ 'MenuCull.lua', 'MenuGetResults.lua', 'MenuApplyPreset.lua',
    'MenuShowPhoto.lua', 'MenuSendMarks.lua' }) do
    shown = {}
    runMenu(item, 'No home folder: ' .. item)
    contains('Lightroom did not say where your user folder is, so Conrod cannot be reached. Nothing was changed.', item)
  end
  eq(#executed, 0, 'Conrod not started')
  eq(currentCatalog._writeCalls, 0, 'nothing written')
end)

test('Show this photo sends the selected photo, starts Conrod and says so briefly', function()
  local photos = racePhotos(3)
  local catalog = setup(photos, trackSpecs(), { state = 'indexed' })
  catalog._selection = { photos[2] }
  local window = openWindow()
  check(click(window, 'Show this photo in Conrod'), 'the button works')
  local request = onlyRequest('open-')
  eq(request.kind, 'open', 'kind')
  eq(request.version, 2, 'version')
  eq(request.path, racePath(2), 'the photo')
  eq(executed[1], COMMAND, 'Conrod is started')
  eq(bezels[1], 'Sent to Conrod. It will show the photo.', 'bezel')
  closeWindow(window)
end)

test('Show this photo is off with nothing selected, and the menu item says why', function()
  local photos = racePhotos(3)
  setup(photos, trackSpecs(), { state = 'indexed' })
  local window = openWindow()
  check(not click(window, 'Show this photo in Conrod'), 'off')
  check(window.props.tipShow:find('Select a photo first.', 1, true), 'reason')
  closeWindow(window)
  runMenu('MenuShowPhoto.lua', 'Show this photo, nothing selected')
  contains('Select a photo first.')
  eq(#requestsWritten('open-'), 0, 'nothing sent')
end)

test('Show this photo falls back to a message where there is no bezel', function()
  local photos = racePhotos(3)
  local catalog = setup(photos, trackSpecs(), { state = 'indexed' })
  catalog._selection = { photos[1] }
  local saved = stubs.LrDialogs.showBezel
  stubs.LrDialogs.showBezel = nil
  runMenu('MenuShowPhoto.lua', 'Show this photo, no bezel')
  stubs.LrDialogs.showBezel = saved
  contains('Sent to Conrod. It will show the photo.')
  eq(#bezels, 0, 'no bezel')
end)

test('Show this photo with Conrod too old or missing says so and sends nothing', function()
  local photos = racePhotos(2)
  local catalog = setup(photos, trackSpecs(), { app = { bridge = false } })
  catalog._selection = { photos[1] }
  runMenu('MenuShowPhoto.lua', 'Show this photo, old Conrod')
  contains('Conrod needs an update')
  eq(#requestsWritten('open-'), 0, 'nothing sent')
end)

test('Send my stars and flags sends what Lightroom has and says how many', function()
  local photos = racePhotos(3)
  photos[1]._rating, photos[1]._pick = 4, -1
  photos[2]._label = 'red'
  local catalog = setup(photos, trackSpecs(), { state = 'indexed' })
  catalog._selection = { photos[1], photos[2] }
  runMenu('MenuSendMarks.lua', 'Send my stars and flags')
  local request = onlyRequest('flags-')
  eq(request.version, 1, 'version')
  eq(request.direction, 'to-conrod', 'direction')
  eq(request.album.label, 'Race', 'album')
  eq(request.album.root, FOLDER, 'root')
  eq(#request.photos, 2, 'two photos')
  eq(request.photos[1].rating, 4, 'stars')
  eq(request.photos[1].pick, -1, 'flag')
  eq(request.photos[2].label, 'red', 'colour')
  contains('Sent the stars, flags and colours of 2 photos to Conrod.')
  eq(#executed, 0, 'Conrod is not started by this one')
  eq(catalog._writeCalls, 0, 'nothing written')

  shown = {}
  catalog._selection = { photos[3] }
  files = {}
  addDir(bridgeDir('in'))
  runMenu('MenuSendMarks.lua', 'Send my stars and flags')
  contains('of 1 photo to Conrod.')
end)

--- Tests: starting Conrod ----------------------------------------------------------

local function launchWith(exe, setupOpts)
  setup(racePhotos(2), trackSpecs(), setupOpts or {})
  installConrod({ exe = exe })
  runMenu('MenuCull.lua', 'Cull in Conrod, quoting')
end

test('Windows: a program path with spaces, & and letters outside ASCII survives', function()
  local exe = 'C:\\Program Files (x86)\\Conrod & Söhne\\Küche\\conrod.exe'
  launchWith(exe)
  eq(executed[1], '"start "" "' .. exe .. '""', 'the exact command')
  eq(#requestsWritten('import-'), 1, 'request written')
end)

test('Windows: a program path with a quote or a percent sign is refused, the request is kept', function()
  for _, exe in ipairs({ 'C:\\100%\\conrod.exe', 'C:\\say "hi"\\conrod.exe' }) do
    executed = {}
    launchWith(exe)
    eq(#executed, 0, 'nothing is run for ' .. exe)
    contains('Your request is saved.', 'said plainly')
  end
end)

test('macOS: the path is single quoted, with quotes inside it handled', function()
  _G.MAC_ENV = true
  local exe = "/Applications/Conrod & Co's/Conrod.app"
  setup(racePhotos(2), trackSpecs(), {})
  addDir('/Applications/Conrod & Co\'s/Conrod.app')
  installConrod({ exe = exe, noFile = true })
  runMenu('MenuCull.lua', 'Cull in Conrod, macOS')
  _G.MAC_ENV = nil
  eq(executed[1], "open '/Applications/Conrod & Co'\\''s/Conrod.app'", 'the exact command')
end)

test('only a real file called conrod, conrod.exe or Conrod.app counts as Conrod', function()
  local bad = {
    { exe = 'C:\\Tools\\evil.exe' },
    { exe = 'C:\\Tools\\conrod.exe.bat' },
    { exe = 'C:\\Tools\\conrod.exe', noFile = true },
    { exe = 'C:\\Tools\\notconrod.exe' },
    { exe = '' },
  }
  for _, case in ipairs(bad) do
    executed = {}
    setup(racePhotos(2), trackSpecs(), { state = 'indexed' })
    installConrod(case)
    if case.exe == 'C:\\Tools\\conrod.exe' then
      addDir(case.exe)
    end
    local App = useModule('App')
    local info
    inLrEnv(function() info = App.info() end)
    eq(info.found, false, 'not Conrod: ' .. case.exe)
    runMenu('MenuCull.lua', 'Cull in Conrod, not Conrod')
    eq(#executed, 0, 'nothing run for ' .. case.exe)
  end
  for _, exe in ipairs({ 'C:\\Tools\\Conrod.EXE', 'C:\\Tools\\conrod.exe', '/usr/bin/conrod' }) do
    setup(racePhotos(2), trackSpecs(), {})
    installConrod({ exe = exe })
    local App = useModule('App')
    local info
    inLrEnv(function() info = App.info() end)
    eq(info.found, true, 'is Conrod: ' .. exe)
  end
end)

test('a program that was chosen by hand is used when the file of Conrod names none', function()
  setup(racePhotos(2), trackSpecs(), {})
  files[bridgeDir('app.json')] = nil
  files[EXE] = 'program'
  prefsStore.conrodExe = EXE
  local App = useModule('App')
  local info
  inLrEnv(function() info = App.info() end)
  eq(info.found, true, 'found')
  eq(info.chosenByHand, true, 'chosen by hand')
  eq(App.canRequest(info), false, 'its version is not known, so requests are off')
end)

--- Tests: Get results ----------------------------------------------------------------

local function resultsScenario(opts)
  opts = opts or {}
  local photos = {}
  photos[1] = makePhoto(racePath(1))
  photos[2] = makePhoto(racePath(2), { rating = 2 })
  photos[3] = makePhoto(racePath(3), { label = 'red' })
  photos[4] = makePhoto(racePath(4), { pick = 1 })
  photos[5] = makePhoto(racePath(5))
  local catalog = setup(photos, trackSpecs(), { state = opts.state or 'done' })
  writeOut('race.json', resultsPackage({
    collection = 'Keepers',
    photos = {
      { path = racePath(1), rating = 4, pick = 1, label = 'green', keywords = { 'Keeper' } },
      { path = racePath(2), rating = 5, pick = -1 },
      { path = racePath(3), label = 'blue' },
      { path = racePath(4), rating = 3, pick = 0 },
      { path = 'D:\\Photos\\Elsewhere\\IMG_0001.CR3', rating = 5, pick = 1 },
    },
  }))
  return catalog, photos
end

test('Get results shows what will change, then writes exactly that and keeps what was set by hand', function()
  local catalog, photos = resultsScenario()
  local window = openWindow()
  check(click(window, 'Get results'), 'the button works')
  local confirm
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'confirm' then
      confirm = dialog
    end
  end
  check(confirm, 'a summary was shown before writing')
  eq(confirm.title, 'Get results: Race', 'headline')
  eq(confirm.actionVerb, 'Apply', 'button')
  eq(confirm.text, table.concat({
    '1 photo will be flagged as a pick.',
    '1 photo will be flagged as rejected.',
    '2 photos will get stars.',
    '1 photo will get a colour.',
    '1 photo will get keywords.',
    '1 photo will be added to the collection "Keepers".',
    '2 photos you already marked stay as they are.',
    '1 photo from Conrod is not in this folder and is left alone.',
    'Rejected is only a flag in Lightroom. No photo is deleted.',
  }, '\n'), 'the summary')
  eq(allWrites(photos[1]), 'rating=4,pickStatus=1,colorNameForLabel=green', 'first photo')
  eq(allWrites(photos[2]), 'pickStatus=-1', 'stars set by hand are kept, the flag is set')
  eq(allWrites(photos[3]), '', 'a colour set by hand is kept')
  eq(allWrites(photos[4]), 'rating=3', 'a flag set by hand is kept, an unflag is not sent, stars are new')
  eq(allWrites(photos[5]), '', 'photo not in the results is not touched')
  eq(photos[2]._rating, 2, 'hand stars stay')
  eq(photos[3]._label, 'red', 'hand colour stays')
  eq(#photos[1]._keywordsAdded, 1, 'keyword added')
  eq(photos[1]._keywordsAdded[1]._name, 'Keeper', 'keyword name')
  local set = catalog._collectionSets[1]
  eq(set._name, 'Conrod', 'collection set')
  eq(set._children[1]._name, 'Keepers', 'collection')
  eq(#set._children[1]._added, 1, 'one photo in it')
  eq(set._children[1]._added[1], photos[1], 'the picked photo')
  eq(catalog._writeNames[1], 'Conrod results', 'one undo step name')
  eq(catalog._writeCalls, 1, 'one write block for five photos')
  for _, photo in ipairs(photos) do
    eq(#photo._presetCalls, 0, 'develop settings are never touched')
  end
  contains('Done. 1 pick, 1 rejected, 2 photos with stars, 1 photo with a colour, 1 photo with keywords, 1 in the collection.')
  contains('Done. 1 pick, 1 rejected, 2 photos with stars, 1 photo with a colour, 1 photo with keywords, 1 in the collection. To undo, press Ctrl+Z (Cmd+Z on a Mac).', 'one block, one press')
  check(inDone('race'), 'results moved to done')
  check(not inOut('race.json'), 'results left out')
  closeWindow(window)
end)

test('the undo hint says how many times to press undo, and is on', function()
  local Text = useModule('Text')
  eq(Text.UNDO_HINT_ENABLED, true, 'on')
  eq(Text.undoHint(1), 'To undo, press Ctrl+Z (Cmd+Z on a Mac).', 'one block')
  eq(Text.undoHint(2), 'To undo, press Ctrl+Z (Cmd+Z on a Mac) 2 times.', 'two blocks')
  eq(Text.undoHint(17), 'To undo, press Ctrl+Z (Cmd+Z on a Mac) 17 times.', 'many blocks')
  local done = { picks = 1, rejects = 0, stars = 0, colours = 0, keywordPhotos = 0, collectionAdds = 0 }
  eq(Text.resultsDone(done, { flags = true }, 3),
    'Done. 1 pick. To undo, press Ctrl+Z (Cmd+Z on a Mac) 3 times.', 'results')
  eq(Text.presetDone(1, 'X', 1), 'Done. 1 photo got the preset "X". To undo, press Ctrl+Z (Cmd+Z on a Mac).', 'preset')
  eq(Text.presetDone(0, 'X', 0), 'Done. 0 photos got the preset "X".', 'nothing kept, no hint')
  Text.UNDO_HINT_ENABLED = false
  eq(Text.presetDone(1, 'X', 1), 'Done. 1 photo got the preset "X".', 'can be turned off')
end)

test('the rejected note is said the first time only', function()
  resultsScenario()
  runMenu('MenuGetResults.lua', 'Get results, first time')
  contains('No photo is deleted.')
  check(prefsStore.rejectNoteSeen, 'remembered')
  local photos = {}
  for index = 1, 2 do
    photos[index] = makePhoto(racePath(index))
  end
  setup(photos, trackSpecs(), { state = 'done' })
  prefsStore.rejectNoteSeen = true
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = -1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, second time')
  lacks('No photo is deleted.', 'not again')
  eq(photos[1]._pick, -1, 'still applied')
end)

test('Replace what I set by hand replaces stars, flags and colours', function()
  local catalog, photos = resultsScenario()
  local window = openWindow()
  tick(window, 'Replace what I set by hand', true)
  click(window, 'Get results')
  contains('Marks you set by hand will be replaced.')
  eq(allWrites(photos[2]), 'rating=5,pickStatus=-1', 'stars replaced')
  eq(allWrites(photos[3]), 'colorNameForLabel=blue', 'colour replaced')
  eq(allWrites(photos[4]), 'rating=3,pickStatus=0', 'flag removed')
  eq(photos[3]._label, 'blue', 'colour')
  closeWindow(window)
end)

test('each tick leaves its kind alone', function()
  for _, off in ipairs({ 'Stars', 'Flags', 'Colours', 'Keywords', 'Collection' }) do
    local catalog, photos = resultsScenario()
    local window = openWindow()
    tick(window, off, false)
    click(window, 'Get results')
    local first = allWrites(photos[1])
    if off == 'Stars' then
      eq(first, 'pickStatus=1,colorNameForLabel=green', 'no stars')
    elseif off == 'Flags' then
      eq(first, 'rating=4,colorNameForLabel=green', 'no flags')
    elseif off == 'Colours' then
      eq(first, 'rating=4,pickStatus=1', 'no colours')
    elseif off == 'Keywords' then
      eq(#photos[1]._keywordsAdded, 0, 'no keywords')
      eq(first, 'rating=4,pickStatus=1,colorNameForLabel=green', 'rest written')
    else
      eq(#catalog._collectionSets, 0, 'no collection made')
    end
    closeWindow(window)
  end
end)

test('Get results with every kind off says there is nothing to change and writes nothing', function()
  local catalog = resultsScenario()
  local window = openWindow()
  for _, name in ipairs({ 'Stars', 'Flags', 'Colours', 'Keywords', 'Collection' }) do
    tick(window, name, false)
  end
  click(window, 'Get results')
  contains('There is nothing to change. Lightroom already has these marks.')
  eq(catalog._writeCalls, 0, 'nothing written')
  check(inOut('race.json'), 'results stay')
  closeWindow(window)
end)

test('cancelling at the summary changes nothing and keeps the results', function()
  local catalog = resultsScenario()
  confirmAnswers = { 'cancel' }
  runMenu('MenuGetResults.lua', 'Get results, cancelled')
  eq(catalog._writeCalls, 0, 'nothing written')
  check(inOut('race.json'), 'results stay')
end)

test('marks changed by hand while the summary was open are still kept', function()
  local catalog, photos = resultsScenario()
  confirmHook = function()
    photos[1]._rating = 1
  end
  runMenu('MenuGetResults.lua', 'Get results, changed meanwhile')
  eq(photos[1]._rating, 1, 'the new hand stars were not replaced')
  eq(photos[1]._pick, 1, 'the rest was written')
end)

test('a virtual copy is never written, only its master', function()
  local master = makePhoto(racePath(1))
  local copy = makePhoto(racePath(1), { virtualCopy = true })
  setup({ master, copy }, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1, rating = 3 } } }))
  runMenu('MenuGetResults.lua', 'Get results, virtual copy')
  eq(allWrites(master), 'rating=3,pickStatus=1', 'master')
  eq(allWrites(copy), '', 'copy')
end)

test('results for another folder are not used', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('other.json', resultsPackage({ root = 'D:\\Photos\\Other', label = 'Other',
    photos = { { path = 'D:\\Photos\\Other\\IMG_0001.CR3', pick = 1 } } }))
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'no keepers count')
  closeWindow(window)
  sleepHook = function() end
  cancelTitle, cancelAtCheck = 'Waiting for Conrod to send the results.', 2
  runMenu('MenuGetResults.lua', 'Get results, other folder')
  eq(photos[1]._pick, nil, 'nothing applied')
  check(inOut('other.json'), 'the other results stay')
  eq(#requestsWritten('results-'), 1, 'fresh results were asked for')
end)

test('only the newest results for the folder are used', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('old.json', resultsPackage({ created = iso(-3600), photos = { { path = racePath(1), pick = -1 } } }))
  writeOut('new.json', resultsPackage({ created = iso(-10), photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, two files')
  eq(photos[1]._pick, 1, 'the newest')
  check(inDone('new'), 'newest used')
  check(not inOut('old.json') and inDone('old'), 'older ones are moved aside with the one used')
  lacks('old.json', 'no file names')
end)

test('results of a subfolder album are used for the folder above it, and the other way round', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('sub.json', resultsPackage({ root = FOLDER .. '\\Day 1', photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, album below')
  eq(photos[1]._pick, 1, 'applied')
  local photos2 = racePhotos(2)
  setup(photos2, trackSpecs(), { state = 'done' })
  writeOut('up.json', resultsPackage({ root = 'D:\\Photos', photos = { { path = racePath(2), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, album above')
  eq(photos2[2]._pick, 1, 'applied')
end)

test('results for a collection match by the photos in it', function()
  local photos = racePhotos(3)
  setup(photos, trackSpecs(), { view = 'collection' })
  writeStatus({ album('done', { label = 'Race picks', root = 'D:\\Photos' }) })
  writeOut('picks.json', resultsPackage({ label = 'Race picks', root = false,
    photos = { { path = racePath(3), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, collection')
  eq(photos[3]._pick, 1, 'applied')
end)

--- Tests: a collection finds its album by where its photos are ----------------------------

local OTHER = 'D:\\Photos\\Other'
local PARENT = 'D:\\Photos'

local function otherPhotos(count, from)
  local photos = {}
  for index = 1, count do
    photos[index] = makePhoto(racePath((from or 0) + index, OTHER))
  end
  return photos
end

local function join(...)
  local all = {}
  for _, list in ipairs({ ... }) do
    for _, photo in ipairs(list) do
      all[#all + 1] = photo
    end
  end
  return all
end

local function collectionScenario(name, photos, opts)
  opts = opts or {}
  local catalog = setup(photos, trackSpecs(), { view = 'collection' })
  catalog._activeSources = { collectionSource(name, photos, opts.smart, opts.id or 7) }
  return catalog
end

test('a collection takes the album its photos are in, not the album with its name', function()
  local photos = racePhotos(3)
  collectionScenario('Best of', photos)
  writeStatus({ album('done', { id = 4, label = 'Bathurst Friday' }) })
  writeOut('friday.json', resultsPackage({ label = 'Bathurst Friday', jobId = 4,
    photos = { { path = racePath(2), pick = 1 } } }))
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. 1 keeper is ready.', 'the album of the photos')
  eq(enabled(window, 'Get results'), true, 'Get results is on')
  check(click(window, 'Get results'), 'the button works')
  eq(photos[2]._pick, 1, 'results applied')
  eq(photos[1]._pick or 0, 0, 'nothing else touched')
  closeWindow(window)
end)

test('two collections called the same in two shoots each get their own shoot', function()
  local mine = racePhotos(3)
  collectionScenario('Picks', mine)
  writeStatus({
    album('done', { id = 1, label = 'Picks', root = OTHER }),
    album('done', { id = 2, label = 'Picks', root = FOLDER }),
  })
  writeOut('other.json', resultsPackage({ label = 'Picks', root = OTHER, jobId = 1, created = iso(-10),
    photos = { { path = racePath(1, OTHER), pick = 1 }, { path = racePath(2, OTHER), pick = 1 },
      { path = racePath(3, OTHER), pick = 1 } } }))
  writeOut('mine.json', resultsPackage({ label = 'Picks', root = FOLDER, jobId = 2, created = iso(-60),
    photos = { { path = racePath(1), pick = 1 } } }))
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. 1 keeper is ready.', 'the results of the right shoot')
  closeWindow(window)
  runMenu('MenuGetResults.lua', 'Get results, two Picks')
  eq(mine[1]._pick, 1, 'applied')
  lacks('not in this folder', 'nothing from the other shoot')
  check(inOut('other.json'), 'the other shoot is not used up')
  check(inDone('mine'), 'the right file is moved aside')
end)

test('a results file whose album holds none of the photos is not offered', function()
  local photos = racePhotos(2)
  collectionScenario('Picks', photos)
  writeStatus({
    album('done', { id = 1, label = 'Picks', root = OTHER }),
    album('done', { id = 2, label = 'Race', root = FOLDER }),
  })
  writeOut('other.json', resultsPackage({ label = 'Picks', root = OTHER, jobId = 1,
    photos = { { path = racePath(1, OTHER), pick = 1 } } }))
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'no results of the other shoot')
  closeWindow(window)
end)

test('photos in several albums: the album with most is taken and the rest is said', function()
  local inRace, inOther = racePhotos(3), otherPhotos(1)
  collectionScenario('Best of', join(inRace, inOther))
  writeStatus({
    album('scanning', { id = 1, label = 'Best of', root = OTHER }),
    album('done', { id = 2, label = 'Race', root = FOLDER }),
  })
  writeOut('race.json', resultsPackage({ jobId = 2,
    photos = { { path = racePath(1), pick = 1 }, { path = racePath(2), pick = 1 } } }))
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'the album that is being worked on first')
  closeWindow(window)
  runMenu('MenuGetResults.lua', 'Get results, spread')
  eq(inRace[1]._pick, 1, 'applied')
  contains('2 photos in this collection have no results from Conrod and are left alone.')
  contains('Conrod has not finished "Best of" yet, so its photos are left out.')
  eq(inOther[1]._pick or 0, 0, 'the photo of the other album is not touched')
  eq(allWrites(inOther[1]), '', 'and nothing was written to it')
end)

test('an equal split goes to the album with the collection name, then to the first', function()
  local photos = join(racePhotos(2), otherPhotos(2))
  collectionScenario('Beta', photos)
  writeStatus({
    album('scanning', { id = 1, label = 'Alpha', root = FOLDER }),
    album('done', { id = 2, label = 'Beta', root = OTHER }),
  })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'the name decides')
  closeWindow(window)

  collectionScenario('Gamma', photos)
  writeStatus({
    album('scanning', { id = 1, label = 'Alpha', root = FOLDER }),
    album('done', { id = 2, label = 'Beta', root = OTHER }),
  })
  window = openWindow()
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'no name matches: the first')
  closeWindow(window)
end)

test('a collection with photos in an album and an album of the same name elsewhere', function()
  local photos = racePhotos(2)
  collectionScenario('Best of', photos)
  writeStatus({
    album('done', { id = 1, label = 'Best of', root = OTHER }),
    album('scanning', { id = 2, label = 'Race', root = FOLDER }),
  })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'where the photos are')
  closeWindow(window)
end)

test('offline photos and virtual copies: copies count once, a missing path is not guessed', function()
  local photos = racePhotos(2)
  photos[#photos + 1] = makePhoto(racePath(1), { virtualCopy = true })
  photos[#photos + 1] = makePhoto(nil)
  photos[#photos + 1] = makePhoto(nil)
  local mine = photos
  collectionScenario('Best of', mine)
  writeStatus({
    album('done', { id = 1, label = 'Best of', root = OTHER }),
    album('done', { id = 2, label = 'Race', root = FOLDER }),
  })
  writeOut('race.json', resultsPackage({ jobId = 2,
    photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, offline')
  eq(photos[1]._pick, 1, 'applied')
  contains('3 photos in this collection have no results from Conrod and are left alone.')
end)

test('when no photo has a path the name is the last resort', function()
  local photos = { makePhoto(nil), makePhoto(nil) }
  collectionScenario('Best of', photos)
  writeStatus({
    album('scanning', { id = 1, label = 'Race', root = FOLDER }),
    album('done', { id = 2, label = 'Best of', root = OTHER }),
  })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'by name')
  closeWindow(window)
  collectionScenario('Other name', photos)
  writeStatus({
    album('scanning', { id = 1, label = 'Race', root = FOLDER }),
    album('done', { id = 2, label = 'Best of', root = OTHER }),
  })
  window = openWindow()
  eq(window.props.stateLine, 'Not in Conrod yet.', 'no name, no album')
  closeWindow(window)
end)

test('an empty collection is not in Conrod', function()
  collectionScenario('Best of', {})
  writeStatus({ album('done', { label = 'Best of' }) })
  local window = openWindow()
  eq(window.props.stateLine, 'Not in Conrod yet.', 'nothing to look for')
  eq(enabled(window, 'Get results'), false, 'no results')
  eq(#batchSizes, 0, 'nothing was read')
  closeWindow(window)
end)

test('a smart collection is read like any other', function()
  local photos = racePhotos(3)
  collectionScenario('Rated 4 and up', photos, { smart = true })
  writeStatus({ album('done', { id = 5, label = 'Race' }) })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'by its photos')
  eq(window.props.folderLine, 'Collection: Rated 4 and up', 'collection line')
  closeWindow(window)
end)

test('without a status file a collection still finds the results of the shoot its photos are in', function()
  local photos = racePhotos(2)
  collectionScenario('Picks', photos)
  writeOut('other.json', resultsPackage({ label = 'Picks', root = OTHER, jobId = 1, created = iso(-10),
    photos = { { path = racePath(1, OTHER), pick = 1 } } }))
  writeOut('mine.json', resultsPackage({ label = 'Picks', root = FOLDER, jobId = 2,
    photos = { { path = racePath(1), pick = 1 }, { path = racePath(2), pick = 1 } } }))
  local window = openWindow()
  eq(window.props.nextLine, 'Next: press Get results.', 'its results are waiting')
  eq(enabled(window, 'Get results'), true, 'Get results is on')
  closeWindow(window)
  runMenu('MenuGetResults.lua', 'Get results, no status')
  eq(photos[1]._pick, 1, 'applied')
  eq(photos[2]._pick, 1, 'applied, from its own shoot')
end)

test('a refresh does not read the paths again, only when the collection changes', function()
  local photos = racePhotos(5000)
  local catalog = collectionScenario('Best of', photos)
  writeStatus({ album('done', { id = 2, label = 'Race' }) })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'found')
  advance(20)
  eq(#batchSizes, 1, 'one batch call for the paths')
  eq(batchSizes[1], 5000, 'all in one call')
  eq(directReads, 0, 'no single photo reads')
  writeStatus({ album('scanning', { id = 2, label = 'Race' }) })
  advance(5)
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'the new news is used')
  eq(#batchSizes, 1, 'new news does not read the photos again')
  photos[#photos + 1] = makePhoto(racePath(5001))
  advance(5)
  eq(#batchSizes, 2, 'a photo more: read again')
  eq(batchSizes[2], 5001, 'one call')
  eq(catalog._writeCalls, 0, 'nothing written')
  closeWindow(window)
end)

test('two collections of the same name and size are not mixed up in the window', function()
  local mine, other = racePhotos(2), otherPhotos(2)
  local catalog = collectionScenario('Picks', mine)
  catalog._activeSources = { collectionSource('Picks', mine, false, 1) }
  writeStatus({
    album('done', { id = 1, label = 'Picks', root = OTHER }),
    album('scanning', { id = 2, label = 'Picks', root = FOLDER }),
  })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'first collection')
  catalog._activeSources = { collectionSource('Picks', other, false, 2) }
  advance(3)
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'second collection')
  closeWindow(window)
end)

test('a folder view still takes its album by the folder, and reads no photos', function()
  local photos = racePhotos(3)
  setup(photos, trackSpecs(), {})
  writeStatus({
    album('done', { id = 1, label = 'Race', root = OTHER }),
    album('scanning', { id = 2, label = 'Whatever it is called', root = FOLDER }),
  })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'by the folder')
  advance(10)
  eq(#batchSizes, 0, 'no photo reads')
  closeWindow(window)
end)

test('a results file with an entry Lightroom would refuse writes the rest and says so', function()
  local photos = racePhotos(5)
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), rating = 5 },
    { path = racePath(2), rating = 6 },
    { path = racePath(3), rating = 2.5 },
    { path = racePath(4), pick = 2 },
    { path = racePath(5), label = 'gray', rating = 2 },
  } }))
  runMenu('MenuGetResults.lua', 'Get results, bad entries')
  eq(catalog._writeCalls, 1, 'one block, no retry')
  eq(photos[1]._rating, 5, 'good one written')
  for index = 2, 5 do
    eq(allWrites(photos[index]), '', 'bad entry not sent: ' .. index)
  end
  contains('4 photos from Conrod could not be used and are left alone.')
  contains('1 photo with stars')
end)

test('rating 0 and "no flag" for photos that have none do not end the batch', function()
  local unrated = makePhoto(racePath(1))
  local fourStars = makePhoto(racePath(2))
  local picked = makePhoto(racePath(3))
  local catalog = setup({ unrated, fourStars, picked }, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), rating = 0, pick = 0 },
    { path = racePath(2), rating = 4 },
    { path = racePath(3), rating = 0, pick = 1, label = 'green' },
  } }))
  runMenu('MenuGetResults.lua', 'Get results, rating 0')
  eq(catalog._writeCalls, 1, 'one block')
  eq(allWrites(unrated), '', 'unrated photo untouched')
  eq(allWrites(fourStars), 'rating=4', 'four stars')
  eq(allWrites(picked), 'pickStatus=1,colorNameForLabel=green', 'rating 0 never sent')
end)

test('rating 0 removes stars only with replace on, and then writes nil, never 0', function()
  local starred = makePhoto(racePath(1), { rating = 3 })
  local unrated = makePhoto(racePath(2))
  local catalog = setup({ starred, unrated }, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), rating = 0 }, { path = racePath(2), rating = 0 } } }))
  local window = openWindow()
  tick(window, 'Replace what I set by hand', true)
  click(window, 'Get results')
  eq(allWrites(starred), 'rating=nil', 'removed with nil')
  eq(starred._rating, nil, 'no stars now')
  eq(allWrites(unrated), '', 'unrated untouched')
  contains('Done.')
  closeWindow(window)
  eq(catalog._writeLog[1].failed, false, 'Lightroom kept the block')
end)

test('flags -1, 0 and 1 are sent when allowed, and a hand flag is kept otherwise', function()
  local photos = {}
  for index = 1, 4 do
    photos[index] = makePhoto(racePath(index), { pick = index > 1 and 1 or nil })
  end
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), pick = -1 }, { path = racePath(2), pick = -1 },
    { path = racePath(3), pick = 0 }, { path = racePath(4), pick = 1 } } }))
  local window = openWindow()
  tick(window, 'Replace what I set by hand', true)
  click(window, 'Get results')
  eq(allWrites(photos[1]), 'pickStatus=-1', 'rejected')
  eq(allWrites(photos[2]), 'pickStatus=-1', 'replaced')
  eq(allWrites(photos[3]), 'pickStatus=0', 'cleared with 0')
  eq(allWrites(photos[4]), '', 'same flag is not sent again')
  closeWindow(window)
end)

test('a colour is never cleared and gray, grey, none and the empty text are never sent', function()
  local photos, entries = {}, {}
  local labels = { 'red', 'yellow', 'green', 'blue', 'purple', 'GREEN', 'gray', 'grey', 'none', '', 'white', 'orange' }
  for index, label in ipairs(labels) do
    photos[index] = makePhoto(racePath(index))
    entries[index] = { path = racePath(index), label = label, rating = 2 }
  end
  local blue = makePhoto(racePath(20), { label = 'blue' })
  photos[#photos + 1] = blue
  entries[#entries + 1] = { path = racePath(20), label = TestJson.null, rating = 2 }
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = entries }))
  local window = openWindow()
  tick(window, 'Replace what I set by hand', true)
  click(window, 'Get results')
  eq(catalog._writeCalls, 1, 'no block was ended')
  for index = 1, 5 do
    eq(photos[index]._label, labels[index], 'colour ' .. index)
  end
  eq(photos[6]._label, 'green', 'upper case folded')
  for index = 7, 12 do
    eq(allWrites(photos[index]), '', 'bad colour, entry skipped: ' .. labels[index])
  end
  eq(allWrites(blue), 'rating=2', 'a null colour never clears')
  eq(blue._label, 'blue', 'colour stays')
  for _, photo in ipairs(photos) do
    for _, entry in ipairs(photo._setLog) do
      if entry.key == 'colorNameForLabel' then
        check(entry.value ~= nil and entry.value ~= '' and entry.value ~= 'none'
          and entry.value ~= 'gray' and entry.value ~= 'grey', 'a colour-clearing value was sent')
      end
    end
  end
  closeWindow(window)
end)

test('a custom colour label counts as a colour set by hand, and is replaced only on request', function()
  local custom = makePhoto(racePath(1), { customLabel = true })
  local plain = makePhoto(racePath(2))
  setup({ custom, plain }, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), label = 'green' }, { path = racePath(2), label = 'green' } } }))
  runMenu('MenuGetResults.lua', 'Get results, custom label')
  eq(allWrites(custom), '', 'custom label kept')
  eq(allWrites(plain), 'colorNameForLabel=green', 'plain photo coloured')
end)

test('a photo Lightroom refuses: its block is undone, the others are written one by one', function()
  local first = makePhoto(racePath(1))
  local bad = makePhoto(racePath(2), { failSets = true })
  local third = makePhoto(racePath(3))
  local catalog = setup({ first, bad, third }, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), rating = 5 }, { path = racePath(2), rating = 4 },
    { path = racePath(3), rating = 3 } } }))
  modalAnswers = { 'other' }
  runMenu('MenuGetResults.lua', 'Get results, one refused')
  eq(catalog._writeCalls, 5, 'the block, then halves until the refused photo is alone')
  eq(catalog._writeLog[1].failed, true, 'the block was ended')
  eq(first._rating, 5, 'first')
  eq(third._rating, 3, 'third')
  eq(bad._rating, nil, 'refused photo unchanged')
  contains('Done. 2 photos with stars.')
  contains('Ctrl+Z (Cmd+Z on a Mac) 2 times.', 'two blocks were kept')
  contains('Lightroom did not accept 1 photo, so it was left as it was.')
  detailsContain('setRawMetadata failed', 'the cause is behind Details')
  check(inOut('race.json'), 'results stay so the rest can be tried again')
end)

test('1,200 photos are written in blocks of 500, keywords and the collection included, and none fail', function()
  local photos, entries = racePhotos(1200)
  for index, entry in ipairs(entries) do
    entry.rating = 3
    entry.pick = index % 2 == 0 and 1 or -1
    entry.label = 'green'
    entry.keywords = { 'Keeper', 'Burst ' .. (index % 5) }
  end
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ collection = 'Keepers', photos = entries }))
  runMenu('MenuGetResults.lua', 'Get results, 1,200 photos')
  eq(catalog._writeCalls, 3, 'three blocks of 500, 500 and 200, no retry')
  for _, index in ipairs({ 1, 600, 1200 }) do
    eq(photos[index]._rating, 3, 'stars')
    eq(photos[index]._label, 'green', 'colour')
    eq(#photos[index]._keywordsAdded, 2, 'both keywords')
  end
  eq(#catalog._collectionSets, 1, 'one set')
  eq(#catalog._collectionSets[1]._children, 1, 'one collection')
  eq(#catalog._collectionSets[1]._children[1]._added, 600, 'picked photos in it')
  eq(catalog._keywords['Keeper']._name, 'Keeper', 'keyword made once')
  lacks('did not accept', 'none failed')
  contains('Ctrl+Z (Cmd+Z on a Mac) 3 times.', 'three blocks kept')
  check(inDone('race'), 'results moved to done')
end)

test('a smart collection called Conrod is not used as our collection set', function()
  local photo = makePhoto(racePath(1))
  local catalog = setup({ photo }, trackSpecs(), { state = 'done' })
  catalog._smartSet = { getName = function() return 'Conrod' end,
    isSmartCollection = function() return true end }
  writeOut('race.json', resultsPackage({ collection = 'Keepers',
    photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, smart collection')
  eq(#catalog._collectionSets, 1, 'our own set was made')
  eq(#catalog._collectionSets[1]._children[1]._added, 1, 'photo in our collection')
end)

-- Real Lightroom Classic 16.0.1 takes every name but an empty one, which
-- undoes the whole block it is in.
test('keywords with a comma, a bar or an accent all arrive, and an empty one costs nothing', function()
  local photo = makePhoto(racePath(1))
  setup({ photo }, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), rating = 4, keywords = { 'BMW M3', '', '  ', ' Sponsor, Inc ', 'a|b', 'x;y', "D'Arcy" } } } }))
  runMenu('MenuGetResults.lua', 'Get results, odd keywords')
  eq(photo._rating, 4, 'stars kept')
  local names = {}
  for index, keyword in ipairs(photo._keywordsAdded) do names[index] = keyword._name end
  eq(table.concat(names, '/'), "BMW M3/Sponsor, Inc/a|b/x;y/D'Arcy", 'every real name')
end)

test('a keyword made in a block Lightroom undid is made again', function()
  local first, second = makePhoto(racePath(1)), makePhoto(racePath(2))
  local catalog = setup({ first, second }, trackSpecs(), { state = 'done' })
  catalog._throwWriteOnCall = 1
  writeOut('race.json', resultsPackage({ photos = {
    { path = racePath(1), keywords = { 'Keeper' } }, { path = racePath(2), keywords = { 'Keeper' } } } }))
  runMenu('MenuGetResults.lua', 'Get results, keyword retry')
  eq(#first._keywordsAdded, 1, 'first keyword')
  eq(#second._keywordsAdded, 1, 'second keyword')
  eq(first._keywordsAdded[1], catalog._keywords['Keeper'], 'the keyword that exists')
  contains('Done. 2 photos with keywords.')
end)

test('Lightroom busy: nothing is changed and it says how to go on', function()
  local photos = racePhotos(3)
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  catalog._abortWriteOnCall = 1
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  modalAnswers = { 'other' }
  runMenu('MenuGetResults.lua', 'Get results, busy')
  contains('Lightroom is busy with something else, so nothing was changed. Wait for it to finish, then press Get results again.')
  eq(photos[1]._pick, nil, 'unchanged')
  check(inOut('race.json'), 'results stay')
  detailsContain('did not run', 'cause behind Details')
end)

test('Lightroom busy half way: says how many were changed and how many were not', function()
  local photos, entries = racePhotos(1200)
  for _, entry in ipairs(entries) do
    entry.pick = 1
  end
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  catalog._abortWriteOnCall = 2
  writeOut('race.json', resultsPackage({ photos = entries }))
  runMenu('MenuGetResults.lua', 'Get results, busy half way')
  contains('Lightroom got busy with something else. 500 photos were changed and 700 photos were left as they were. Wait for it to finish, then press Get results again.')
  eq(photos[500]._pick, 1, 'first block kept')
  eq(photos[501]._pick, nil, 'second block not run')
  check(inOut('race.json'), 'results stay')
end)

test('cancelling between blocks says how many were changed and keeps the results', function()
  local photos, entries = racePhotos(1200)
  for _, entry in ipairs(entries) do
    entry.pick = 1
  end
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = entries }))
  cancelScopeIndex, cancelAtCheck = 4, 2
  runMenu('MenuGetResults.lua', 'Get results, cancelled half way')
  contains('Stopped. 500 photos were changed and 700 photos were left as they were. Press Get results again to carry on.')
  eq(photos[500]._pick, 1, 'first block kept')
  eq(photos[501]._pick, nil, 'rest not written')
  check(inOut('race.json'), 'results stay')
end)

test('5,000 photos are read in batches and written in blocks, yielding all along', function()
  local photos, entries = racePhotos(5000)
  for _, entry in ipairs(entries) do
    entry.pick = 1
  end
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = entries }))
  runMenu('MenuGetResults.lua', 'Get results, 5,000 photos')
  eq(directReads, 0, 'no photo was read one by one')
  for _, size in ipairs(batchSizes) do
    check(size <= 500, 'a read of ' .. size .. ' photos at once')
  end
  check(#batchSizes >= 20, 'read in slices, got ' .. #batchSizes)
  eq(catalog._writeCalls, 10, 'blocks of 500')
  eq(photos[5000]._pick, 1, 'last photo')
  check(yieldCalls >= 10 + 20, 'yielded between slices and blocks, got ' .. yieldCalls)
  contains('Done. 5000 picks.')
end)

test('values Lightroom refuses are turned down before any write block starts', function()
  local Write = useModule('Write')
  eq(Write.valueProblem(0, nil, nil) ~= nil, true, 'rating 0')
  eq(Write.valueProblem(6, nil, nil) ~= nil, true, 'rating 6')
  eq(Write.valueProblem(2.5, nil, nil) ~= nil, true, 'rating 2.5')
  eq(Write.valueProblem(nil, 2, nil) ~= nil, true, 'flag 2')
  for _, label in ipairs({ 'gray', 'grey', 'none', '', 'white', 'orange', 'Red' }) do
    eq(Write.valueProblem(nil, nil, label) ~= nil, true, 'colour ' .. label)
  end
  eq(Write.valueProblem(5, -1, 'purple'), nil, 'good values')
  eq(Write.valueProblem(nil, 0, nil), nil, 'flag 0 is fine')
end)

test('a write block that returns nothing and never ran is not counted as applied', function()
  local photos = racePhotos(2)
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  catalog._neverRuns = true
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, block never ran')
  contains('Lightroom is busy with something else, so nothing was changed.')
  eq(photos[1]._pick, nil, 'unchanged')
  check(inOut('race.json'), 'results stay')
end)

test('a write block that ran and returned nothing (older Lightroom) is counted', function()
  local photos = racePhotos(2)
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  catalog._writeReturnNil = true
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, older Lightroom')
  eq(photos[1]._pick, 1, 'applied')
  contains('Done. 1 pick.')
end)

test('one photo Lightroom refuses among 500 costs a few blocks, not 500', function()
  local photos, entries = racePhotos(500)
  for _, entry in ipairs(entries) do
    entry.pick = 1
  end
  photos[300]._failSets = true
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = entries }))
  runMenu('MenuGetResults.lua', 'Get results, one refused of 500')
  local kept = 0
  for _, entry in ipairs(catalog._writeLog) do
    if not entry.failed then
      kept = kept + 1
    end
  end
  check(catalog._writeCalls <= 20, 'blocks used: ' .. catalog._writeCalls)
  eq(photos[300]._pick, nil, 'the refused photo is left alone')
  for index = 1, 500 do
    if index ~= 300 then
      eq(photos[index]._pick, 1, 'photo ' .. index)
    end
  end
  contains('Done. 499 picks.')
  contains(string.format('Ctrl+Z (Cmd+Z on a Mac) %d times.', kept), 'the real number of kept blocks')
  contains('Lightroom did not accept 1 photo, so it was left as it was.')
  check(inOut('race.json'), 'results stay')
end)

test('two refused photos among 1,000 still use few blocks', function()
  local photos, entries = racePhotos(1000)
  for _, entry in ipairs(entries) do
    entry.pick = 1
  end
  photos[10]._failSets, photos[900]._failSets = true, true
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = entries }))
  runMenu('MenuGetResults.lua', 'Get results, two refused of 1,000')
  check(catalog._writeCalls <= 45, 'blocks used: ' .. catalog._writeCalls)
  eq(photos[10]._pick, nil, 'first refused')
  eq(photos[900]._pick, nil, 'second refused')
  eq(photos[11]._pick, 1, 'neighbour')
  contains('Lightroom did not accept 2 photos, so they were left as they were.')
end)

test('a results file that is too new for the plug-in is said plainly and changes nothing', function()
  local photos = racePhotos(2)
  local catalog = setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ version = 3, photos = { { path = racePath(1), pick = 1 } } }))
  modalAnswers = { 'other' }
  runMenu('MenuGetResults.lua', 'Get results, too new')
  contains('This plug-in is older than Conrod and cannot read what Conrod sent. Nothing was changed.')
  detailsContain('version 3', 'cause')
  eq(catalog._writeCalls, 0, 'nothing written')
  check(inOut('race.json'), 'results stay')
end)

test('a results file that cannot be read is left out of the way and listed under Troubleshooting only', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('broken.json', '{ this is not json')
  writeOut('wrong.json', TestJson.encode({ format = 'something', version = 1, photos = {} }))
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'not counted as results')
  closeWindow(window)
  lacks('broken', 'no file names in normal text')
end)

--- Tests: Get results when Conrod has to make the results first ----------------------

local function waitScenario(state)
  local photos = racePhotos(3)
  local catalog = setup(photos, trackSpecs(), { state = state or 'done' })
  return catalog, photos
end

local WAITING = 'Waiting for Conrod to send the results.'

local function freshPackage(pick)
  return resultsPackage({ created = iso(0), photos = { { path = racePath(1), pick = pick } } })
end

test('with no results waiting, Get results asks Conrod for them and waits for the file', function()
  local catalog, photos = waitScenario()
  answerRequests = false
  sleepHook = function(count)
    if count == 3 then
      writeOut('race.json', freshPackage(1))
    end
  end
  local window = openWindow()
  check(click(window, 'Get results'), 'the button works')
  local request = onlyRequest('results-')
  eq(request.kind, 'results', 'kind')
  eq(request.version, 2, 'version')
  eq(request.direction, 'to-conrod', 'direction')
  eq(request.path, FOLDER, 'the album')
  eq(#executed, 0, 'a Conrod that answers quickly is not started')
  eq(sleepCount >= 3 and photos[1]._pick, 1, 'the results were applied once they came')
  local waiting = false
  for _, scope in ipairs(progressScopes) do
    if scope._title == WAITING then
      waiting = true
      eq(scope._done, true, 'progress ended')
    end
  end
  check(waiting, 'a cancellable progress bar was shown')
  contains('Done. 1 pick.')
  closeWindow(window)
end)

test('results from the end of the scan are not used while Conrod can send what was decided since', function()
  local catalog, photos = waitScenario()
  writeOut('race.json', resultsPackage({ created = iso(-3600), photos = { { path = racePath(1), pick = 1 } } }))
  answerRequests = false
  sleepHook = function(count)
    if count == 2 then
      writeOut('later.json', freshPackage(-1))
    end
  end
  runMenu('MenuGetResults.lua', 'Get results, decided since')
  eq(#executed, 0, 'Conrod is not started')
  eq(sleepCount, 2, 'no more waiting than needed')
  eq(photos[1]._pick, -1, 'what was decided since')
  lacks('Conrod did not answer')
  check(inDone('later') and inDone('race') and not inOut('race.json'), 'both put away')
  eq(#requestsWritten('results-'), 1, 'one request')
end)

test('a Conrod that answers after the quick wait is started once, and the wait goes on', function()
  local catalog, photos = waitScenario()
  writeOut('race.json', resultsPackage({ created = iso(-3600), photos = { { path = racePath(1), pick = 1 } } }))
  answerRequests = false
  sleepHook = function(count)
    if count == 12 then
      writeOut('later.json', freshPackage(-1))
    end
  end
  runMenu('MenuGetResults.lua', 'Get results, late answer')
  eq(#executed, 1, 'started once')
  eq(executed[1], COMMAND, 'Conrod is started')
  check(sleepCount >= 12, 'waited on')
  eq(photos[1]._pick, -1, 'what was decided since')
  local bars = 0
  for _, scope in ipairs(progressScopes) do
    if scope._title == WAITING then
      bars = bars + 1
    end
  end
  eq(bars, 1, 'one progress bar throughout')
end)

test('when Conrod does not answer the older results are used, and the summary says so', function()
  local catalog, photos = waitScenario()
  local created = os.time() - 3600
  writeOut('race.json', resultsPackage({ created = os.date('!%Y-%m-%dT%H:%M:%SZ', created),
    photos = { { path = racePath(1), pick = 1 } } }))
  answerRequests = false
  local window = openWindow()
  check(click(window, 'Get results'), 'the button works')
  check(sleptTotal >= 60, 'waited about a minute, waited ' .. sleptTotal)
  eq(#executed, 1, 'Conrod was started once')
  local confirm
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'confirm' then
      confirm = dialog
    end
  end
  check(confirm, 'a summary was shown')
  local moment = os.date('*t', created)
  local months = { 'Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec' }
  local said = string.format('Conrod did not answer. These are the results from %d %s, %02d:%02d.',
    moment.day, months[moment.month], moment.hour, moment.min)
  eq(confirm.text:sub(1, #said), said, 'says so before Apply')
  contains('1 photo will be flagged as a pick.')
  check(not confirm.text:find('[\226][\128][\148]'), 'no em dash')
  eq(#requestsWritten('results-'), 0, 'the request nobody took does not stay behind')
  eq(photos[1]._pick, 1, 'applied after the summary')
  closeWindow(window)
end)

test('an entry list Conrod could not read is told before Apply, and only then', function()
  local catalog, photos = waitScenario()
  local package = resultsPackage({ created = iso(-3600), photos = { { path = racePath(1), pick = 1 } } })
  answerRequests = false
  writeOut('race.json', package)
  runMenu('MenuGetResults.lua', 'Get results')
  lacks('could not read your entry list')
  photos[1]._pick = 0
  writeOut('race2.json', (package:gsub('^{', '{"entry_list_unread":true,', 1)))
  runMenu('MenuGetResults.lua', 'Get results')
  contains('Conrod could not read your entry list, so the keywords that come from it are missing.')
  eq(photos[1]._pick, 1, 'applied all the same')
end)

test('Conrod that cannot be started with older results waiting: they are offered with the sentence', function()
  local catalog, photos = waitScenario()
  writeOut('race.json', resultsPackage({ created = iso(-3600), photos = { { path = racePath(1), pick = 1 } } }))
  answerRequests = false
  executeCode = 1
  runMenu('MenuGetResults.lua', 'Get results, cannot start')
  contains('Conrod did not answer. These are the results from ')
  eq(photos[1]._pick, 1, 'applied')
  eq(#requestsWritten('results-'), 0, 'no request left')
end)

test('Conrod that cannot be started and no results waiting says so', function()
  local catalog, photos = waitScenario()
  answerRequests = false
  executeCode = 1
  runMenu('MenuGetResults.lua', 'Get results, cannot start, nothing waiting')
  contains('Conrod could not be started. Open it yourself, then try again.')
  eq(catalog._writeCalls, 0, 'nothing written')
  eq(#requestsWritten('results-'), 0, 'no request left')
end)

test('cancelling the wait with results already waiting changes nothing and leaves no request', function()
  local catalog, photos = waitScenario()
  writeOut('race.json', resultsPackage({ created = iso(-3600), photos = { { path = racePath(1), pick = 1 } } }))
  answerRequests = false
  cancelTitle, cancelAtCheck = WAITING, 3
  runMenu('MenuGetResults.lua', 'Get results, cancelled with results waiting')
  contains('Stopped waiting. Nothing was changed.')
  eq(catalog._writeCalls, 0, 'nothing written')
  eq(photos[1]._pick, nil, 'not applied')
  check(inOut('race.json'), 'the results stay')
  eq(#requestsWritten('results-'), 0, 'no request left')
  eq(#executed, 0, 'Conrod was not started')
end)

test('a request Conrod already took is not touched when the wait ends', function()
  local catalog, photos = waitScenario()
  answerRequests = false
  sleepHook = function(count)
    if count == 1 then
      local inbox = bridgeDir('in') .. '/'
      for path, text in pairs(files) do
        local leaf = path:sub(#inbox + 1)
        if path:sub(1, #inbox) == inbox and leaf:match('^results%-') then
          files[inbox .. '.taken/' .. leaf] = text
          files[path] = nil
        end
      end
    end
  end
  runMenu('MenuGetResults.lua', 'Get results, taken but not answered')
  eq(#requestsWritten('results-'), 1, 'the taken request stays where Conrod put it')
end)

test('waiting for results can be cancelled and changes nothing', function()
  local catalog, photos = waitScenario()
  cancelTitle, cancelAtCheck = 'Waiting for Conrod to send the results.', 3
  runMenu('MenuGetResults.lua', 'Get results, cancelled wait')
  contains('Stopped waiting. Nothing was changed.')
  eq(catalog._writeCalls, 0, 'nothing written')
  eq(sleepCount, 2, 'stopped at once')
end)

test('waiting for results ends after a minute and says so', function()
  local catalog, photos = waitScenario()
  runMenu('MenuGetResults.lua', 'Get results, timed out')
  contains('Conrod did not send the results in time. Nothing was changed. Open Conrod and make sure it is running, then press Get results again.')
  check(sleptTotal >= 60 and sleptTotal <= 61, 'waited about a minute, waited ' .. sleptTotal)
  eq(catalog._writeCalls, 0, 'nothing written')
  lacks('timeout', 'no technical word')
end)

test('results that were already waiting before the request are not taken for the new ones', function()
  local catalog, photos = waitScenario()
  writeOut('stale.json', resultsPackage({ root = 'D:\\Photos\\Other', photos = {} }))
  runMenu('MenuGetResults.lua', 'Get results, timed out')
  contains('Conrod did not send the results in time.')
end)

test('Get results while Conrod is still working says how far it is', function()
  local catalog = waitScenario('scanning')
  runMenu('MenuGetResults.lua', 'Get results, still working')
  contains('Conrod is still working on this folder: 10 of 40 photos. Press Get results when it has finished.')
  eq(#requestsWritten('results-'), 0, 'nothing asked')
end)

test('Get results before Conrod has finished says to wait', function()
  for _, state in ipairs({ 'indexed', 'queued', 'stopped', 'error' }) do
    shown = {}
    waitScenario(state)
    runMenu('MenuGetResults.lua', 'Get results, not finished')
    contains('Conrod has not finished this folder yet. Press Get results when it has.', state)
  end
end)

test('Get results for a folder that is not in Conrod says so', function()
  setup(racePhotos(2), trackSpecs(), {})
  writeStatus({})
  runMenu('MenuGetResults.lua', 'Get results, not in Conrod')
  contains('This folder is not in Conrod yet. Press Cull in Conrod first.')
end)

test('Get results with no news from Conrod says to open it once', function()
  setup(racePhotos(2), trackSpecs(), {})
  runMenu('MenuGetResults.lua', 'Get results, no news')
  contains('Conrod has not told Lightroom anything yet. Open Conrod once, then try again.')
  setup(racePhotos(2), trackSpecs(), { state = 'done', age = 5 * 86400 })
  shown = {}
  runMenu('MenuGetResults.lua', 'Get results, old news')
  contains('The last news from Conrod is 5 days ago. It may be out of date.')
  files[bridgeDir('status') .. '/albums.json'] = 'not json'
  shown = {}
  runMenu('MenuGetResults.lua', 'Get results, bad news')
  contains('What Conrod wrote could not be read.')
end)

test('Get results with Conrod too old to ask says so, but results already waiting still work', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done', app = { bridge = 1 } })
  runMenu('MenuGetResults.lua', 'Get results, old Conrod')
  contains('Conrod needs an update before it can work with Lightroom like this. Update Conrod, then try again.')
  eq(#requestsWritten('results-'), 0, 'no request')
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, old Conrod, results waiting')
  eq(photos[1]._pick, 1, 'applied')
end)

test('Get results with no folder open asks for the folder that was culled', function()
  setup(racePhotos(2), trackSpecs(), { view = 'none', state = 'done' })
  runMenu('MenuGetResults.lua', 'Get results, nothing open')
  contains('Open the folder or the collection you culled, then press Get results.')
end)

--- Tests: Get results covers every album the photos in view belong to ----------------------

local function confirmTextOf()
  local text
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'confirm' then
      text = dialog.text
    end
  end
  return text
end

local function progressBarsOf(title)
  local number = 0
  for _, scope in ipairs(progressScopes) do
    if scope._title == title then
      number = number + 1
    end
  end
  return number
end

local function requestsOf()
  local list = requestsWritten('results-')
  table.sort(list, function(a, b) return a.data.job_id < b.data.job_id end)
  return list
end

test('two albums with the same folder: each is asked by its number, one summary for both', function()
  local photos = racePhotos(4)
  setup(photos, trackSpecs(), {})
  writeStatus({
    album('done', { id = 1, label = 'Card A' }),
    album('done', { id = 2, label = 'Card B' }),
  })
  writeOut('a.json', resultsPackage({ label = 'Card A', jobId = 1, created = iso(-3600),
    photos = { { path = racePath(1), pick = 1 }, { path = racePath(2), pick = 1 } } }))
  writeOut('b.json', resultsPackage({ label = 'Card B', jobId = 2, created = iso(-3600),
    photos = { { path = racePath(3), pick = -1 }, { path = racePath(4), rating = 4 } } }))
  local window = openWindow()
  eq(enabled(window, 'Get results'), true, 'the button works')
  check(click(window, 'Get results'), 'pressed')
  local asked = requestsOf()
  eq(#asked, 2, 'one request for each album')
  eq(asked[1].data.job_id, 1, 'the first album by its number')
  eq(asked[2].data.job_id, 2, 'the second album by its number')
  eq(asked[1].data.path, FOLDER, 'and its folder')
  eq(asked[2].data.path, FOLDER, 'the same one')
  eq(#executed, 0, 'a Conrod that answers is not started')
  local text = confirmTextOf()
  check(text, 'one summary')
  check(text:find('2 photos will be flagged as picks.', 1, true), 'totals of both albums: ' .. text)
  check(text:find('1 photo will be flagged as rejected.', 1, true), 'totals of both albums: ' .. text)
  check(text:find('1 photo will get stars.', 1, true), 'totals of both albums: ' .. text)
  eq(photos[1]._pick, 1, 'album A')
  eq(photos[2]._pick, 1, 'album A')
  eq(photos[3]._pick, -1, 'album B')
  eq(photos[4]._rating, 4, 'album B')
  eq(progressBarsOf('Waiting for Conrod to send the results.'), 1, 'one waiting bar')
  check(not inOut('a.json') and not inOut('b.json'), 'every file of both albums is put away')
  closeWindow(window)
end)

test('a collection over two albums takes each photo from one file, the newest album first', function()
  local photos = racePhotos(3)
  collectionScenario('Both days', photos)
  writeStatus({
    album('done', { id = 1, label = 'Day 1' }),
    album('done', { id = 2, label = 'Day 2' }),
  })
  writeOut('one.json', resultsPackage({ label = 'Day 1', jobId = 1, collection = 'Keepers - Day 1',
    photos = { { path = racePath(1), pick = -1 }, { path = racePath(2), pick = -1 },
      { path = racePath(3), pick = -1 } } }))
  writeOut('two.json', resultsPackage({ label = 'Day 2', jobId = 2, collection = 'Keepers - Day 2',
    photos = { { path = racePath(2), pick = 1 }, { path = racePath(3), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, two albums')
  eq(photos[1]._pick, -1, 'only the older album has this photo')
  eq(photos[2]._pick, 1, 'a photo of both albums comes from the newest album')
  eq(photos[3]._pick, 1, 'also this one')
  eq(allWrites(photos[2]), 'pickStatus=1', 'written once')
  eq(allWrites(photos[3]), 'pickStatus=1', 'written once')
  local text = confirmTextOf()
  check(text:find('1 photo will be flagged as rejected.', 1, true), 'totals over both: ' .. tostring(text))
  check(text:find('2 photos will be flagged as picks.', 1, true), 'totals over both')
  check(not text:find('no results', 1, true), 'nothing is said of photos without results when there are none')
end)

test('each album keeps its own collection and the summary names them without getting long', function()
  local photos = racePhotos(2)
  local catalog = collectionScenario('Both days', photos)
  writeStatus({
    album('done', { id = 1, label = 'Day 1' }),
    album('done', { id = 2, label = 'Day 2' }),
  })
  writeOut('one.json', resultsPackage({ jobId = 1, collection = 'Conrod keepers - Day 1',
    photos = { { path = racePath(1), pick = 1 } } }))
  writeOut('two.json', resultsPackage({ jobId = 2, collection = 'Conrod keepers - Day 2',
    photos = { { path = racePath(2), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, two collections')
  check(confirmTextOf():find('2 photos will be added to the collections "Conrod keepers - Day 2" and "Conrod keepers - Day 1".', 1, true),
    'both named: ' .. tostring(confirmTextOf()))
  eq(#catalog._collectionSets[1]._children, 2, 'two collections')
  for _, child in ipairs(catalog._collectionSets[1]._children) do
    eq(#child._added, 1, 'one photo in each')
  end
  contains('To undo, press Ctrl+Z (Cmd+Z on a Mac).', 'the undo hint is still there')
end)

test('the undo hint counts the steps of both albums together', function()
  local photos, first, second = racePhotos(600), {}, {}
  for index, photo in ipairs(photos) do
    local list = index <= 300 and first or second
    list[#list + 1] = { path = photo._path, pick = 1 }
  end
  collectionScenario('Both', photos)
  writeStatus({
    album('done', { id = 1, label = 'Day 1' }),
    album('done', { id = 2, label = 'Day 2' }),
  })
  writeOut('one.json', resultsPackage({ jobId = 1, photos = first }))
  writeOut('two.json', resultsPackage({ jobId = 2, photos = second }))
  runMenu('MenuGetResults.lua', 'Get results, 600 over two albums')
  contains('Done. 600 picks.')
  contains('Ctrl+Z (Cmd+Z on a Mac) 2 times.', 'two write blocks in all')
end)

test('photos of an album that is still being scanned are left out, in one sentence with its name', function()
  local inRace, inOther = racePhotos(2), otherPhotos(2)
  collectionScenario('Both', join(inRace, inOther))
  writeStatus({
    album('done', { id = 1, label = 'Race', root = FOLDER }),
    album('scanning', { id = 2, label = 'Other shoot', root = OTHER }),
  })
  writeOut('race.json', resultsPackage({ jobId = 1,
    photos = { { path = racePath(1), pick = 1 }, { path = racePath(2), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, one scanning')
  eq(#requestsWritten('results-'), 1, 'only the finished album is asked')
  eq(inRace[1]._pick, 1, 'the others still come')
  local text = confirmTextOf()
  check(text:find('Conrod has not finished "Other shoot" yet, so its photos are left out.', 1, true), text)
  check(text:find('2 photos in this collection have no results from Conrod and are left alone.', 1, true), text)
end)

test('an album one folder up that holds none of the photos has no part in the summary', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), {})
  writeStatus({
    album('done', { id = 1, label = 'Race' }),
    album('done', { id = 2, label = 'Event', root = PARENT }),
  })
  silentAlbums[1], silentAlbums[2] = true, true
  writeOut('race.json', resultsPackage({ jobId = 1, created = iso(-60),
    photos = { { path = racePath(1), pick = 1 }, { path = racePath(2), pick = -1 } } }))
  writeOut('event.json', resultsPackage({ jobId = 2, created = iso(-7200), root = PARENT, label = 'Event',
    photos = { { path = PARENT .. '\\elsewhere\\x.CR3', pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, album above')
  local text = confirmTextOf()
  check(not text:find('not in this folder', 1, true), text)
  check(text:find('Conrod did not answer. These are the results from', 1, true), text)
  eq(photos[1]._pick, 1, 'applied')
  check(inDone('race'), 'the used one is put away')
  check(inOut('event.json'), 'the other one stays for its own folder')
end)

test('the window says what the album with the name or the one being scanned does, and the button never says no', function()
  local photos = join(racePhotos(2), otherPhotos(2))
  collectionScenario('Beta', photos)
  writeStatus({
    album('scanning', { id = 1, label = 'Alpha', root = FOLDER }),
    album('done', { id = 2, label = 'Gamma', root = OTHER }),
  })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod is working: 10 of 40 photos.', 'the one that is being scanned')
  eq(enabled(window, 'Get results'), true, 'but a finished album can bring its results')
  closeWindow(window)
  collectionScenario('Gamma', photos)
  writeStatus({
    album('scanning', { id = 1, label = 'Alpha', root = FOLDER }),
    album('done', { id = 2, label = 'Gamma', root = OTHER }),
  })
  window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'the name decides first')
  closeWindow(window)
end)

test('an album that does not answer is told apart: older results with its name, or left out', function()
  local photos = racePhotos(4)
  collectionScenario('Both', photos)
  writeStatus({
    album('done', { id = 1, label = 'Card A' }),
    album('done', { id = 2, label = 'Card B' }),
  })
  silentAlbums[2] = true
  writeOut('a.json', resultsPackage({ jobId = 1, created = iso(-7200),
    photos = { { path = racePath(1), pick = 1 }, { path = racePath(2), pick = 1 } } }))
  writeOut('b.json', resultsPackage({ jobId = 2, created = iso(-3600),
    photos = { { path = racePath(3), pick = 1 }, { path = racePath(4), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, one silent')
  local text = confirmTextOf()
  local moment = os.date('*t', os.time() - 3600)
  local months = { 'Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec' }
  local said = string.format('Conrod did not answer for "Card B". Its results are from %d %s, %02d:%02d.',
    moment.day, months[moment.month], moment.hour, moment.min)
  eq(text:sub(1, #said), said, 'names the album and the time')
  eq(#executed, 0, 'Conrod answered the other album, so it is running and is not started')
  check(sleptTotal >= 60 and sleptTotal < 130, 'one bounded wait for both, not one each: ' .. sleptTotal)
  eq(photos[1]._pick, 1, 'the one that answered')
  eq(photos[4]._pick, 1, 'the older ones are still used')
  eq(#requestsWritten('results-'), 2, 'both requests were taken by Conrod and stay where it put them')

  -- nothing older for the silent album: its photos are left out, and said
  collectionScenario('Both', photos)
  writeStatus({
    album('done', { id = 1, label = 'Card A' }),
    album('done', { id = 2, label = 'Card B' }),
  })
  silentAlbums[2] = true
  writeOut('a.json', resultsPackage({ jobId = 1, created = iso(-7200),
    photos = { { path = racePath(1), pick = 1 } } }))
  dialogs = {}
  runMenu('MenuGetResults.lua', 'Get results, one silent, nothing older')
  local again = confirmTextOf() or textOf('normal')
  check(again:find('Conrod did not answer for "Card B", so its photos are left out.', 1, true), again)
  check(again:find('3 photos in this collection have no results from Conrod and are left alone.', 1, true), again)
end)

test('a drive root over many albums asks only the closest ones, and waits once for all of them', function()
  local photos = racePhotos(3)
  setup(photos, trackSpecs(), {})
  local list = {}
  for index = 1, 14 do
    list[index] = album('done', { id = index, label = 'Cam ' .. index,
      root = string.format('%s\\Cam %02d', FOLDER, index) })
  end
  writeStatus(list)
  for index = 1, 14 do
    writeOut(string.format('cam%02d.json', index), resultsPackage({ jobId = index,
      root = string.format('%s\\Cam %02d', FOLDER, index), created = iso(-3600),
      photos = { { path = string.format('%s\\Cam %02d\\IMG_0001.CR3', FOLDER, index), pick = 1 } } }))
  end
  local started = os.clock()
  runMenu('MenuGetResults.lua', 'Get results, many albums')
  eq(#requestsWritten('results-'), Actions and Actions.MAX_ASKED or 10, 'ten requests, no more')
  check(os.clock() - started < 20, 'quick')
  check(sleptTotal < 20, 'one short wait: ' .. sleptTotal)
end)

test('Get results with several albums and an old Conrod works from what already waits', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { app = { bridge = 1 } })
  writeStatus({
    album('done', { id = 1, label = 'Card A' }),
    album('done', { id = 2, label = 'Card B' }),
  })
  writeOut('b.json', resultsPackage({ jobId = 2, photos = { { path = racePath(2), pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, old Conrod, two albums')
  eq(photos[2]._pick, 1, 'applied')
  eq(#requestsWritten('results-'), 0, 'nothing asked of a Conrod that cannot be asked')
end)

test('Apply a preset finds the preset file of a second album with the same folder', function()
  local photos = racePhotos(2)
  collectionScenario('Both', photos)
  writeStatus({
    album('done', { id = 1, label = 'Card A' }),
    album('done', { id = 2, label = 'Card B' }),
  })
  local entries = { { path = racePath(1) }, { path = racePath(2) } }
  writeOut('theirs.json', presetPackage({ jobId = 2, photos = entries }))
  local window = openWindow()
  eq(enabled(window, 'Apply a preset'), true, 'the preset of the second album is found')
  closeWindow(window)
end)

--- Tests: an album Conrod keeps under the name of its share --------------------------------

-- Lightroom says Z:\\Race (or the share itself); Conrod's album was made with
-- the share's own name. Conrod writes the other spellings as `aliases`.
local SHARE = '\\\\nas\\share\\Race'
local LETTER = 'Z:\\Race'

local function sharePhotos(count, root)
  local photos, entries, stored = {}, {}, {}
  for index = 1, count do
    local leaf = string.format('\\IMG_%04d.CR3', index)
    photos[index] = makePhoto(root .. leaf)
    entries[index] = { path = root .. leaf }
    stored[index] = { path = SHARE .. leaf, pick = index == 1 and 1 or 0 }
  end
  return photos, entries, stored
end

local function shareScenario(root, aliases, state)
  local photos, entries, stored = sharePhotos(3, root)
  setup(photos, trackSpecs(), { state = state or 'done' })
  currentCatalog._activeSources = { folderSource(root, photos) }
  writeStatus({ album(state or 'done', { root = SHARE, aliases = aliases }) })
  return photos, entries, stored
end

test('the window finds an album stored under the share by the letter, and by the share', function()
  for _, case in ipairs({
    { root = LETTER, aliases = { LETTER } },
    { root = LETTER, aliases = { 'Y:\\Race', LETTER } },
    { root = SHARE .. '\\Day 1', aliases = { LETTER } },
    { root = SHARE, aliases = { LETTER } },
  }) do
    shareScenario(case.root, case.aliases)
    local window = openWindow()
    eq(window.props.stateLine, 'Conrod has finished. The results are ready.', case.root)
    closeWindow(window)
  end
  shareScenario(LETTER, nil)
  local window = openWindow()
  check(window.props.stateLine ~= 'Conrod has finished. The results are ready.',
    'without aliases the letter is not the share')
  closeWindow(window)
end)

test('a collection of an album stored under the share finds it by the letters of its photos', function()
  local photos = sharePhotos(2, LETTER)
  setup(photos, trackSpecs(), { view = 'collection' })
  writeStatus({ album('done', { label = 'Race picks', root = SHARE, aliases = { LETTER } }) })
  local window = openWindow()
  eq(window.props.stateLine, 'Conrod has finished. The results are ready.', 'state')
  closeWindow(window)
end)

test('Get results matches photos Lightroom knows by the letter to the paths of the share', function()
  local photos, _, stored = shareScenario(LETTER, { LETTER })
  writeOut('race.json', resultsPackage({ root = SHARE, aliases = { LETTER }, photos = stored }))
  runMenu('MenuGetResults.lua', 'Get results, share album')
  eq(photos[1]._pick, 1, 'applied by the letter')
  contains('Done. 1 pick.')
end)

test('Get results matches photos Lightroom knows by a second letter of the share', function()
  local photos, _, stored = shareScenario('Y:\\Race', { LETTER, 'Y:\\Race' })
  writeOut('race.json', resultsPackage({ root = SHARE, aliases = { LETTER, 'Y:\\Race' }, photos = stored }))
  runMenu('MenuGetResults.lua', 'Get results, second letter')
  eq(photos[1]._pick, 1, 'applied')
end)

test('Get results matches photos Lightroom knows by the share to an album stored under a letter', function()
  local root = LETTER
  local photos = {}
  local stored = {}
  for index = 1, 3 do
    local leaf = string.format('\\IMG_%04d.CR3', index)
    photos[index] = makePhoto(SHARE .. leaf)
    stored[index] = { path = root .. leaf, pick = index == 1 and 1 or 0 }
  end
  setup(photos, trackSpecs(), { state = 'done' })
  currentCatalog._activeSources = { folderSource(SHARE, photos) }
  writeStatus({ album('done', { root = root, aliases = { SHARE } }) })
  writeOut('race.json', resultsPackage({ root = root, aliases = { SHARE }, photos = stored }))
  runMenu('MenuGetResults.lua', 'Get results, album under a letter')
  eq(photos[1]._pick, 1, 'applied')
end)

test('a package of the share is not used for a folder of another share', function()
  local photos, _, stored = shareScenario('Y:\\Elsewhere', { LETTER })
  writeOut('race.json', resultsPackage({ root = SHARE, aliases = { LETTER }, photos = stored }))
  runMenu('MenuGetResults.lua', 'Get results, other folder')
  eq(photos[1]._pick, nil, 'nothing applied')
end)

test('Apply a preset matches photos Lightroom knows by the letter to the paths of the share', function()
  local photos, entries = shareScenario(LETTER, { LETTER })
  for index, entry in ipairs(entries) do
    entries[index] = { path = SHARE .. entry.path:sub(#LETTER + 1) }
  end
  writeOut('preset.json', presetPackage({ root = SHARE, aliases = { LETTER }, photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, share album')
  eq(#photos[1]._presetCalls, 1, 'applied by the letter')
  eq(#photos[3]._presetCalls, 1, 'all of them')
end)

test('paths are compared under every spelling of their folder', function()
  local Util = useModule('Util')
  local roots = { SHARE, LETTER, 'Y:\\Race' }
  eq(Util.matchRoot('z:/race/day 1', roots), 'inside', 'below the letter')
  eq(Util.matchRoot('\\\\NAS\\Share\\race', roots), 'same', 'the share itself')
  eq(Util.matchRoot('Z:\\Other', roots), nil, 'another folder')
  eq(Util.matchRoot('Z:\\Race', nil), nil, 'no roots')
  local keys = Util.keys('Z:\\Race\\IMG_1.CR3', roots)
  eq(keys[1], 'z:\\race\\img_1.cr3', 'its own key first')
  eq(#keys, 3, 'one more per other spelling')
  local row = Util.lookup({ ['\\\\nas\\share\\race\\img_1.cr3'] = 'found' }, 'Z:\\Race\\IMG_1.CR3', roots)
  eq(row, 'found', 'found under the share')
  eq(Util.lookup({}, 'Z:\\Race\\IMG_1.CR3', roots), nil, 'nothing')
  eq(#Util.keys('Z:\\Race\\IMG_1.CR3', nil), 1, 'no roots, no more keys')
  local drive = Util.keys('\\\\nas\\share\\a.CR3', { '\\\\nas\\share', 'Z:\\' })
  eq(drive[2], 'z:\\a.cr3', 'a drive root')
  eq(Util.keys('\\\\nas\\share', { '\\\\nas\\share', 'Z:\\' })[2], 'z:\\', 'the drive itself')
end)

--- Tests: Apply a preset ----------------------------------------------------------------

local function presetScenario(count, opts)
  opts = opts or {}
  local photos, entries = racePhotos(count or 3, opts.photo)
  local catalog, presets = setup(photos, opts.specs or trackSpecs(), { state = 'done' })
  writeOut('preset.json', presetPackage({ photos = entries, includeEdited = opts.includeEdited,
    preset = opts.preset }))
  return catalog, photos, presets, entries
end

test('a collection gets the newest preset of the albums its photos are in, and the rest is said', function()
  local inRace, inOther = racePhotos(2), otherPhotos(1)
  collectionScenario('Best of', join(inRace, inOther))
  writeStatus({
    album('done', { id = 1, label = 'Best of', root = OTHER }),
    album('done', { id = 2, label = 'Race', root = FOLDER }),
  })
  local function entriesOf(photos)
    local list = {}
    for index, photo in ipairs(photos) do
      list[index] = { path = photo._path }
    end
    return list
  end
  writeOut('theirs.json', presetPackage({ root = OTHER, created = iso(-5), photos = entriesOf(inOther) }))
  writeOut('mine.json', presetPackage({ root = FOLDER, photos = entriesOf(inRace) }))
  local window = openWindow()
  check(click(window, 'Apply a preset'), 'pressed')
  local confirm
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'confirm' then
      confirm = dialog
    end
  end
  check(confirm, 'a summary was shown first')
  eq(confirm.text, table.concat({
    '1 photo will get the preset "Track Warm".',
    '2 photos in this collection are not in the folder Conrod worked on and are left alone.',
  }, '\n'), 'summary')
  eq(#inOther[1]._presetCalls, 1, 'the newest preset file is the one that is used')
  eq(#inRace[1]._presetCalls, 0, 'not applied to a photo of the other album')
  closeWindow(window)
end)

test('Apply a preset shows what will happen, applies the named preset and says what changed', function()
  local catalog, photos, presets = presetScenario(4)
  photos[2]._edited = true
  photos[3]._isVideo = true
  local window = openWindow()
  check(enabled(window, 'Apply a preset'), 'the button works')
  check(click(window, 'Apply a preset'), 'pressed')
  local confirm
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'confirm' then
      confirm = dialog
    end
  end
  check(confirm, 'a summary was shown first')
  eq(confirm.text, table.concat({
    '2 photos will get the preset "Track Warm".',
    '1 photo already has edits and is left alone.',
    '1 video or other file is left alone.',
  }, '\n'), 'summary')
  eq(#photos[1]._presetCalls, 1, 'first photo')
  eq(photos[1]._presetCalls[1].preset, presets[1], 'the preset Lightroom listed')
  eq(photos[1]._presetCalls[1].plugin, nil, 'no plug-in argument')
  eq(#photos[2]._presetCalls, 0, 'edited photo skipped')
  eq(#photos[3]._presetCalls, 0, 'video skipped')
  eq(#photos[4]._presetCalls, 1, 'fourth photo')
  for _, photo in ipairs(photos) do
    eq(next(photo._sets), nil, 'no stars, flags or colours are written')
    eq(#photo._keywordsAdded, 0, 'no keywords')
  end
  eq(catalog._collectionSets[1], nil, 'no collection')
  eq(catalog._writeNames[1], 'Apply Conrod preset: Track Warm', 'undo step name')
  contains('Done. 2 photos got the preset "Track Warm".')
  check(inDone('preset'), 'preset file moved to done')
  eq(#presetByIdCalls, 0, 'the preset is never looked up by an id')
  closeWindow(window)
end)

test('include_edited true applies to edited photos without searching for edits', function()
  local catalog, photos = presetScenario(2, { includeEdited = true })
  photos[1]._edited = true
  runMenu('MenuApplyPreset.lua', 'Apply a preset, include edited')
  eq(#photos[1]._presetCalls, 1, 'edited photo gets it')
  eq(catalog._findPhotosCalls, 0, 'no search')
end)

test('include_edited as anything but true leaves edited photos alone', function()
  local photos, entries = racePhotos(2)
  photos[1]._edited = true
  setup(photos, trackSpecs(), { state = 'done' })
  local text = presetPackage({ photos = entries }):gsub('"include_edited":%s*null', '"include_edited":"true"')
  writeOut('preset.json', text)
  runMenu('MenuApplyPreset.lua', 'Apply a preset, include edited as text')
  eq(#photos[1]._presetCalls, 0, 'edited photo skipped')
  eq(#photos[2]._presetCalls, 1, 'other photo')
end)

test('a named group must match exactly; an ungrouped English preset still works', function()
  local specs = {
    { name = 'Track Warm', group = 'Other group' },
    { name = 'Track Warm', group = 'Racing' },
    { name = 'Soft', group = nil },
  }
  local photos, entries = racePhotos(1)
  local catalog, presets = setup(photos, specs, { state = 'done' })
  writeOut('preset.json', presetPackage({ photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, group')
  eq(photos[1]._presetCalls[1].preset, presets[2], 'the one in the named group')

  local second = makePhoto(racePath(1))
  local _, morePresets = setup({ second }, specs, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Soft', group = nil },
    photos = { { path = racePath(1) } } }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, no group')
  eq(second._presetCalls[1].preset, morePresets[3], 'found in User Presets')

  local third = makePhoto(racePath(1))
  setup({ third }, { { name = 'Soft', group = 'Racing' } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Soft', group = 'User Presets' },
    photos = { { path = racePath(1) } } }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, wrong group')
  eq(#third._presetCalls, 0, 'an explicit group never matches another group')
  contains('Lightroom does not know the preset "Soft" in the group "User Presets" yet.')
end)

test('an ungrouped preset can be in a German folder', function()
  local photos, entries = racePhotos(1)
  local _, presets = setup(photos, { { name = 'Soft', group = 'Benutzer-Presets' } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Soft' }, photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, German folder')
  eq(#photos[1]._presetCalls, 1, 'applied once')
  eq(photos[1]._presetCalls[1].preset, presets[1], 'matched by name')
end)

test('an ungrouped preset prefers User Presets over another group', function()
  local photos, entries = racePhotos(1)
  local _, presets = setup(photos, { { name = 'Soft', group = 'Racing' }, { name = 'Soft' } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Soft', group = '' }, photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, two groups')
  eq(#photos[1]._presetCalls, 1, 'applied once')
  eq(photos[1]._presetCalls[1].preset, presets[2], 'matched in User Presets')
end)

test('two matches in User Presets are ambiguous', function()
  local photos, entries = racePhotos(1)
  setup(photos, { { name = 'Soft' }, { name = 'Soft' } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Soft' }, photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, two default matches')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  contains('Lightroom has more than one preset called "Soft"')
end)

test('an ungrouped preset in two German folders is ambiguous', function()
  local photos, entries = racePhotos(1)
  setup(photos, { { name = 'Soft', group = 'Benutzer-Presets' },
    { name = 'Soft', group = 'Rennsport' } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Soft' }, photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, two German groups')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  contains('Lightroom has more than one preset called "Soft". Rename one of them')
  check(inOut('preset.json'), 'the file stays')
end)

test('an unreadable folder blocks both preferred and fallback matches', function()
  for _, group in ipairs({ 'User Presets', 'Benutzer-Presets' }) do
    local photos, entries = racePhotos(1)
    setup(photos, { { name = 'Soft', group = group },
      { name = 'Other', group = 'Racing', failPresets = true } }, { state = 'done' })
    writeOut('preset.json', presetPackage({ preset = { name = 'Soft' }, photos = entries }))
    runMenu('MenuApplyPreset.lua', 'Apply a preset, unreadable after ' .. group)
    eq(#photos[1]._presetCalls, 0, 'nothing applied')
    check(inOut('preset.json'), 'the file stays')
  end
end)

test('a missing ungrouped preset does not name a folder', function()
  local photos, entries = racePhotos(1)
  setup(photos, {}, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Soft' }, photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, unknown without a group')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  contains('Lightroom does not know the preset "Soft" yet.')
end)

test('a preset id inside the file never redirects the match', function()
  local photos, entries = racePhotos(1)
  local _, presets = setup(photos, {
    { name = 'Track Warm', group = 'Racing', uuid = 'uuid-track-1' },
    { name = 'Decoy', group = 'Racing', uuid = 'uuid-decoy' } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ photos = entries,
    preset = { name = 'Track Warm', group = 'Racing', uuid = 'uuid-decoy' } }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, id ignored')
  eq(photos[1]._presetCalls[1].preset, presets[1], 'matched by name')
end)

test('two presets with the same name in one group change nothing', function()
  local photos, entries = racePhotos(1)
  setup(photos, { { name = 'Track Warm', group = 'Racing' }, { name = 'Track Warm', group = 'Racing' } },
    { state = 'done' })
  writeOut('preset.json', presetPackage({ photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, ambiguous')
  contains('Lightroom has more than one preset called "Track Warm" in the group "Racing". Rename one of them, then press Apply a preset again. Nothing was changed.')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  check(inOut('preset.json'), 'the file stays')
end)

test('a preset Lightroom does not know changes nothing and says what to do', function()
  local photos, entries = racePhotos(1)
  setup(photos, {}, { state = 'done' })
  writeOut('preset.json', presetPackage({ photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, unknown')
  contains('Lightroom does not know the preset "Track Warm" in the group "Racing" yet. Restart Lightroom, or import the preset in Lightroom, then press Apply a preset again. Nothing was changed.')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  check(inOut('preset.json'), 'the file stays')
end)

test('non-ASCII names and paths, other slashes and other case still match', function()
  local path = 'D:\\Photos\\Race\\Ünï_0001.CR3'
  local photo = makePhoto(path)
  setup({ photo }, { { name = 'Pôle Chaud', group = 'Course été' } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ preset = { name = 'Pôle Chaud', group = 'Course été' },
    photos = { { path = 'd:/photos/race/Ünï_0001.cr3' } } }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, non-ASCII')
  eq(#photo._presetCalls, 1, 'applied')
  contains('"Pôle Chaud"')
end)

test('an unreadable preset folder is said plainly and changes nothing', function()
  local photos, entries = racePhotos(1)
  setup(photos, { { name = 'Track Warm', group = 'Racing', failPresets = true } }, { state = 'done' })
  writeOut('preset.json', presetPackage({ photos = entries }))
  modalAnswers = { 'other' }
  runMenu('MenuApplyPreset.lua', 'Apply a preset, unreadable')
  contains("Lightroom's presets could not be read, so nothing was changed. Restart Lightroom and try again.")
  detailsContain('getDevelopPresets failed', 'cause behind Details')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
end)

test('a failing search for edited photos stops everything', function()
  local catalog, photos = presetScenario(2)
  catalog._findPhotosError = true
  modalAnswers = { 'other' }
  runMenu('MenuApplyPreset.lua', 'Apply a preset, search fails')
  contains('Conrod could not tell which photos already have edits, so nothing was changed. Try again in a moment.')
  detailsContain('hasAdjustments search failed', 'cause behind Details')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  eq(catalog._writeCalls, 0, 'nothing written')
end)

test('photos that are not in this folder are counted and left alone', function()
  local photos, entries = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  entries[3] = { path = 'D:\\Photos\\Elsewhere\\IMG_0001.CR3' }
  entries[4] = { path = 'D:\\Photos\\Elsewhere\\IMG_0002.CR3' }
  writeOut('preset.json', presetPackage({ photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, others')
  local text
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'confirm' then
      text = dialog.text
    end
  end
  check(text:find('2 photos from Conrod are not in this folder and are left alone.', 1, true), text)
end)

test('nothing to apply says why and changes nothing', function()
  local catalog, photos = presetScenario(2)
  photos[1]._edited, photos[2]._edited = true, true
  runMenu('MenuApplyPreset.lua', 'Apply a preset, nothing to do')
  contains('There is nothing to apply. All the photos already have edits, are in other folders, or are videos. Nothing was changed.')
  eq(catalog._writeCalls, 0, 'nothing written')
end)

test('cancelling at the summary changes nothing and keeps the preset', function()
  local catalog, photos = presetScenario(2)
  confirmAnswers = { 'cancel' }
  runMenu('MenuApplyPreset.lua', 'Apply a preset, cancelled')
  eq(catalog._writeCalls, 0, 'nothing written')
  check(inOut('preset.json'), 'the file stays')
end)

test('cancelling between blocks says how many were changed', function()
  local catalog, photos = presetScenario(1200)
  cancelScopeIndex, cancelAtCheck = 2, 2
  runMenu('MenuApplyPreset.lua', 'Apply a preset, cancelled half way')
  contains('Stopped. 500 photos were changed and 700 photos were left as they were. Press Apply a preset again to carry on.')
  eq(#photos[500]._presetCalls, 1, 'first block kept')
  eq(#photos[501]._presetCalls, 0, 'rest not applied')
  check(inOut('preset.json'), 'the file stays')
end)

test('Lightroom busy: a block that never ran is not counted', function()
  local catalog, photos = presetScenario(1200)
  catalog._abortWriteOnCall = 2
  runMenu('MenuApplyPreset.lua', 'Apply a preset, busy')
  contains('Lightroom got busy with something else. 500 photos were changed and 700 photos were left as they were. Wait for it to finish, then press Apply a preset again.')
  eq(#photos[501]._presetCalls, 0, 'second block not applied')
  check(inOut('preset.json'), 'the file stays')
end)

test('a block that ran and was ended by Lightroom is undone, then tried photo by photo', function()
  local catalog, photos = presetScenario(3, { photo = nil })
  photos[2]._failPreset = true
  modalAnswers = { 'other' }
  runMenu('MenuApplyPreset.lua', 'Apply a preset, one refused')
  eq(catalog._writeCalls, 5, 'the block, then halves until the refused photo is alone')
  eq(#photos[1]._presetCalls, 1, 'first applied')
  eq(#photos[2]._presetCalls, 0, 'refused photo unchanged')
  eq(#photos[3]._presetCalls, 1, 'third applied')
  contains('Done. 2 photos got the preset "Track Warm". To undo, press Ctrl+Z (Cmd+Z on a Mac) 2 times.')
  contains('Lightroom did not accept 1 photo, so it was left as it was.')
  detailsContain('applyDevelopPreset failed', 'cause behind Details')
  check(inOut('preset.json'), 'the file stays')
end)

test('a preset on 1,200 photos is three blocks and says to undo three times', function()
  local catalog, photos = presetScenario(1200)
  runMenu('MenuApplyPreset.lua', 'Apply a preset, 1,200 photos')
  eq(catalog._writeCalls, 3, 'blocks of 500, 500 and 200')
  contains('Done. 1200 photos got the preset "Track Warm". To undo, press Ctrl+Z (Cmd+Z on a Mac) 3 times.')
end)

test('one refused photo among 500 in a preset costs a few blocks', function()
  local catalog, photos = presetScenario(500)
  photos[123]._failPreset = true
  runMenu('MenuApplyPreset.lua', 'Apply a preset, one refused of 500')
  check(catalog._writeCalls <= 20, 'blocks used: ' .. catalog._writeCalls)
  eq(#photos[123]._presetCalls, 0, 'refused photo left alone')
  eq(#photos[124]._presetCalls, 1, 'neighbour done')
  contains('Done. 499 photos got the preset')
end)

test('presets that are too new, or results sent as a preset, are never applied', function()
  local photos, entries = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('preset.json', presetPackage({ version = 3, photos = entries }))
  modalAnswers = { 'other' }
  runMenu('MenuApplyPreset.lua', 'Apply a preset, too new')
  contains('This plug-in is older than Conrod and cannot read what Conrod sent.')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  for _, text in ipairs({ presetPackage({ kind = 'verdicts', photos = entries }),
    presetPackage({ kind = TestJson.null, photos = entries }) }) do
    shown = {}
    writeOut('preset.json', text)
    runMenu('MenuApplyPreset.lua', 'Apply a preset, wrong kind')
    contains('No preset from Conrod is waiting for this folder.')
    eq(#photos[1]._presetCalls, 0, 'nothing applied')
  end
end)

test('a preset file never writes stars, flags, colours, keywords or collections', function()
  local catalog, photos = presetScenario(2)
  local text = presetPackage({ photos = {
    { path = racePath(1), rating = 5, pick = 1, label = 'red', keywords = { 'Keeper' } },
    { path = racePath(2), rating = 5, pick = 1 } } })
  writeOut('preset.json', text)
  runMenu('MenuApplyPreset.lua', 'Apply a preset, extra fields')
  for _, photo in ipairs(photos) do
    eq(next(photo._sets), nil, 'no marks')
    eq(#photo._keywordsAdded, 0, 'no keywords')
    eq(#photo._presetCalls, 1, 'preset applied')
  end
  eq(#catalog._collectionSets, 0, 'no collection')
end)

test('results are never applied as a preset', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, only results waiting')
  contains('No preset from Conrod is waiting for this folder.')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
  eq(photos[1]._pick, nil, 'results are not applied either')
end)

test('a Lightroom with no preset list says so and turns the button off', function()
  local catalog, photos = presetScenario(2)
  local saved = stubs.LrApplication.developPresetFolders
  stubs.LrApplication.developPresetFolders = nil
  local window = openWindow()
  eq(enabled(window, 'Apply a preset'), false, 'off')
  check(window.props.tipPreset:find('This version of Lightroom cannot apply presets from Conrod.', 1, true),
    'reason')
  closeWindow(window)
  runMenu('MenuApplyPreset.lua', 'Apply a preset, old Lightroom')
  stubs.LrApplication.developPresetFolders = saved
  contains('This version of Lightroom cannot apply presets from Conrod. Nothing was changed.')
  eq(#photos[1]._presetCalls, 0, 'nothing applied')
end)

test('a Lightroom whose photos cannot take a preset says so and changes nothing', function()
  local catalog, photos = presetScenario(2)
  photos[1].applyDevelopPreset = nil
  runMenu('MenuApplyPreset.lua', 'Apply a preset, photos cannot')
  contains('This version of Lightroom cannot apply presets from Conrod. Nothing was changed.')
  eq(catalog._writeCalls, 0, 'nothing written')
end)

test('no preset waiting: the button is off with a reason, the menu item says so', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  local window = openWindow()
  eq(enabled(window, 'Apply a preset'), false, 'off')
  check(window.props.tipPreset:find('No preset from Conrod is waiting for this folder.', 1, true), 'reason')
  closeWindow(window)
  runMenu('MenuApplyPreset.lua', 'Apply a preset, none waiting')
  contains('No preset from Conrod is waiting for this folder.')
end)

test('the preset for another folder is not used', function()
  local photos, entries = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('preset.json', presetPackage({ root = 'D:\\Photos\\Other', photos = entries }))
  runMenu('MenuApplyPreset.lua', 'Apply a preset, other folder')
  contains('No preset from Conrod is waiting for this folder.')
end)

--- Tests: the Plug-in Manager page ------------------------------------------------------

local function managerSections()
  local provider
  inLrEnv(function() provider = dofile(pluginDir .. '/PluginInfo.lua') end)
  local factory = stubs.LrView.osFactory()
  local props = stubs.LrBinding.makePropertyTable()
  local sections
  inLrEnv(function() sections = provider.sectionsForTopOfDialog(factory, props) end)
  currentScreen = 'Plug-in Manager'
  for _, section in ipairs(sections) do
    local zone = section.title == 'Troubleshooting' and 'troubleshooting' or 'normal'
    for _, text in ipairs(viewTexts(section, props)) do
      record(zone, text)
    end
  end
  return sections, props
end

local function managerButton(sections, props, title)
  local found
  for _, section in ipairs(sections) do
    walk(section, props, function(node)
      if node.kind == 'push_button' and node.spec.title == title then
        found = node
      end
    end)
  end
  return found
end

local function managerTexts(sections, props, zone)
  local parts = {}
  for _, section in ipairs(sections) do
    local isTrouble = section.title == 'Troubleshooting'
    if (zone == 'troubleshooting') == isTrouble then
      for _, text in ipairs(viewTexts(section, props)) do
        parts[#parts + 1] = text
      end
    end
  end
  return table.concat(parts, '\n')
end

test('the Plug-in Manager says Conrod was found, with its version, and that nothing is waiting', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  local sections, props = managerSections()
  eq(sections[1].title, 'Conrod', 'first part')
  eq(sections[2].title, 'Troubleshooting', 'second part')
  eq(props.appLine, 'Conrod 2.0.0 was found.', 'found')
  eq(props.waitingLine, 'Nothing from Conrod is waiting.', 'nothing waiting')
  local normal = managerTexts(sections, props, 'normal')
  check(not normal:find('Shared folder', 1, true), 'no technical lines in the top part')
  local trouble = managerTexts(sections, props, 'troubleshooting')
  check(trouble:find('Shared folder: ' .. HOME_ROOT, 1, true), 'folder in Troubleshooting')
  check(trouble:find('Conrod bridge version: 2', 1, true), 'versions in Troubleshooting')
  check(trouble:find('Status file: ok', 1, true), 'status in Troubleshooting')
end)

test('the Plug-in Manager says what is waiting, and how old', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  writeOut('preset.json', presetPackage({ photos = { { path = racePath(1) } } }))
  writeOut('broken.json', 'nope')
  local sections, props = managerSections()
  eq(props.waitingLine, '1 set of results and 1 preset waiting. The newest came just now.', 'waiting')
  eq(props.hasWaiting, true, 'show what is waiting is on')
  zoneOverride = 'troubleshooting'
  local node = managerButton(sections, props, 'Show what is waiting')
  run(function() node.spec.action() end)
  zoneOverride = nil
  local last = dialogs[#dialogs]
  check(last.text:find('unreadable', 1, true), 'a file that cannot be read is listed there')
  check(last.text:find('preset', 1, true), 'a preset is listed there')
end)

test('the Plug-in Manager says when Conrod is too old, or not there, or still scanning', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done', app = { bridge = false } })
  local _, props = managerSections()
  eq(props.appLine, 'Conrod was found, but it needs an update before it can work with Lightroom like this.', 'too old')
  setup(racePhotos(2), trackSpecs(), { state = 'done', app = { bridge = 1 } })
  _, props = managerSections()
  eq(props.appLine, 'Conrod was found, but it needs an update before it can work with Lightroom like this.', 'too old, version 1')
  setup(racePhotos(2), trackSpecs(), { conrod = false })
  local sections
  sections, props = managerSections()
  eq(props.appLine, 'Conrod was not found. Open Conrod once, then look here again.', 'not found')
  eq(props.canChoose, true, 'Choose Conrod is offered')
  setup(racePhotos(2), trackSpecs(), { state = 'scanning' })
  _, props = managerSections()
  eq(props.canChoose, false, 'Choose Conrod is not offered when Conrod is found')
end)

test('Choose Conrod takes a real Conrod and refuses anything else', function()
  setup(racePhotos(2), trackSpecs(), { conrod = false })
  local sections, props = managerSections()
  local node = managerButton(sections, props, 'Choose Conrod...')
  check(node, 'the button exists')
  files['C:\\Tools\\evil.exe'] = 'program'
  openPanelResult = { 'C:\\Tools\\evil.exe' }
  run(function() node.spec.action() end)
  contains('That is not Conrod. Choose conrod.exe (on a Mac, Conrod.app).')
  eq(prefsStore.conrodExe, nil, 'not stored')
  files[EXE] = 'program'
  openPanelResult = { EXE }
  run(function() node.spec.action() end)
  eq(prefsStore.conrodExe, EXE, 'stored')
  contains('Conrod was chosen. Open Conrod once so it can say which version it is.')
  openPanelResult = nil
  run(function() node.spec.action() end)
  eq(prefsStore.conrodExe, EXE, 'cancelling the chooser changes nothing')
end)

test('Open the shared folder shows the folder in the file manager', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  local sections, props = managerSections()
  local node = managerButton(sections, props, 'Open the shared folder')
  run(function() node.spec.action() end)
  eq(revealed[1], HOME_ROOT .. '/.conrod/bridge', 'the folder')
end)

test('the Plug-in Manager says plainly when the home folder is not known', function()
  setup(racePhotos(2), trackSpecs(), {})
  homePathValue = nil
  local sections, props = managerSections()
  eq(props.hasFolder, false, 'no folder button')
  eq(props.waitingLine, 'Nothing from Conrod is waiting.', 'no guess')
  check(managerTexts(sections, props, 'troubleshooting'):find('did not say where home is', 1, true),
    'said in Troubleshooting')
end)

test('a Plug-in Manager page whose files cannot load still shows a plain message and the cause', function()
  local copy = (os.getenv('TMPDIR') or '/tmp') .. '/conrod-broken-plugin-2'
  os.execute('rm -rf ' .. copy .. ' && cp -r "' .. pluginDir .. '" ' .. copy)
  local handle = io.open(copy .. '/Manager.lua', 'ab')
  handle:write('\nthis is not lua (\n')
  handle:close()
  setup({}, trackSpecs())
  local saved = _G._PLUGIN
  _G._PLUGIN = { path = copy }
  local sections
  local ok, problem = pcall(function()
    inLrEnv(function()
      local provider = dofile(copy .. '/PluginInfo.lua')
      sections = provider.sectionsForTopOfDialog(stubs.LrView.osFactory(), stubs.LrBinding.makePropertyTable())
    end)
  end)
  _G._PLUGIN = saved
  check(ok, tostring(problem))
  local texts = viewTexts(sections, nil)
  check(texts[1]:find('Conrod could not start.', 1, true), 'plain sentence')
  check(texts[#texts]:find('Manager.lua could not be loaded', 1, true), 'cause in the box')
  os.execute('rm -rf ' .. copy)
end)

--- Tests: older Lightroom, errors and everything unexpected -----------------------------

test('without LrPrefs the choices still work for as long as Lightroom is open', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  local saved = stubs.LrPrefs
  stubs.LrPrefs = nil
  local ok, problem = pcall(function()
    local window = openWindow()
    tick(window, 'Keywords', false)
    eq(window.props.keywords, false, 'the tick works')
    closeWindow(window)
  end)
  stubs.LrPrefs = saved
  check(ok, tostring(problem))
end)

test('a progress bar Lightroom cannot make does not stop the work', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  local saved = stubs.LrProgressScope
  stubs.LrProgressScope = function() error('no progress here') end
  runMenu('MenuGetResults.lua', 'Get results, no progress bar')
  stubs.LrProgressScope = saved
  eq(photos[1]._pick, 1, 'applied')
end)

test('without LrTasks.sleep the wait still ends and never spins', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  local saved, savedYield = stubs.LrTasks.sleep, stubs.LrTasks.yield
  stubs.LrTasks.sleep = nil
  stubs.LrTasks.yield = function()
    clockNow = clockNow + 1
    yieldCalls = yieldCalls + 1
    mayYield()
  end
  runMenu('MenuGetResults.lua', 'Get results, no sleep')
  stubs.LrTasks.sleep, stubs.LrTasks.yield = saved, savedYield
  contains('Conrod did not send the results in time.')
  check(yieldCalls > 0, 'the task gave way to Lightroom')
end)

test('every call newer than SDK 6 sits behind a check that it exists', function()
  local newer = {
    { use = 'LrDialogs.presentFloatingDialog(', guard = 'type(LrDialogs.presentFloatingDialog)' },
    { use = 'LrDialogs.showBezel(', guard = 'type(LrDialogs.showBezel)' },
    { use = 'LrApplication.developPresetFolders()', guard = 'type(LrApplication.developPresetFolders)' },
    { use = ':applyDevelopPreset(', guard = 'type(photo.applyDevelopPreset)' },
    { use = "import 'LrPrefs'", guard = "Util.pcall(import, 'LrPrefs')" },
    { use = 'LrTasks.sleep(', guard = 'type(LrTasks.sleep)' },
    { use = 'LrTasks.pcall(', guard = 'type(LrTasks.pcall)' },
  }
  for _, name in ipairs(pluginFiles()) do
    local handle = io.open(pluginDir .. '/' .. name, 'rb')
    local code = handle:read('*a')
    handle:close()
    for _, entry in ipairs(newer) do
      if code:find(entry.use, 1, true) then
        check(code:find(entry.guard, 1, true), name .. ' uses ' .. entry.use .. ' without ' .. entry.guard)
      end
    end
  end
end)

test('something unexpected is said plainly, with the cause behind Details, and nothing was changed', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  local saved = stubs.LrApplication.activeCatalog
  stubs.LrApplication.activeCatalog = function() error('boom: internal detail') end
  modalAnswers = { 'other' }
  runMenu('MenuCull.lua', 'Something unexpected')
  stubs.LrApplication.activeCatalog = saved
  contains('Something went wrong. Nothing was changed. Try again. If it keeps happening, send the details to the Conrod team.')
  lacks('boom', 'the cause is not in the sentence')
  detailsContain('boom: internal detail', 'cause')
end)

test('something unexpected after some photos changed says so', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1 } } }))
  local saved = stubs.LrDialogs.message
  stubs.LrDialogs.message = function() error('could not show it') end
  modalAnswers = { 'other' }
  runMenu('MenuGetResults.lua', 'Something unexpected, after a change')
  stubs.LrDialogs.message = saved
  eq(photos[1]._pick, 1, 'the change was made')
  contains('Something went wrong. Some photos were changed before it stopped. Press the same button again to finish.')
  detailsContain('could not show it', 'cause')
end)

test('something unexpected in a button of the window is said the same way', function()
  local catalog = setup(racePhotos(2), trackSpecs(), { state = 'indexed' })
  local window = openWindow()
  local saved = stubs.LrApplication.activeCatalog
  stubs.LrApplication.activeCatalog = function() error('boom in a button') end
  modalAnswers = { 'other' }
  advance(0)
  click(window, 'Cull in Conrod')
  stubs.LrApplication.activeCatalog = saved
  contains('Something went wrong. Nothing was changed.')
  detailsContain('boom in a button', 'cause')
  closeWindow(window)
end)

test('a folder that cannot be read is said plainly', function()
  local photos = racePhotos(2)
  setup(photos, trackSpecs(), { state = 'indexed' })
  currentCatalog._activeSources[1].getPhotos = function() error('cannot list') end
  modalAnswers = { 'other' }
  runMenu('MenuCull.lua', 'Cull in Conrod, folder unreadable')
  contains('Something went wrong. Nothing was changed.')
  detailsContain('cannot list', 'cause')
  eq(#requestsWritten('import-'), 0, 'nothing sent')
end)

test('an empty folder has nothing to send', function()
  setup({}, trackSpecs(), { state = 'indexed' })
  runMenu('MenuCull.lua', 'Cull in Conrod, empty')
  contains('There are no photos to send to Conrod here.')
  eq(#requestsWritten('import-'), 0, 'nothing sent')
end)

test('cancelling while the photos are read sends nothing', function()
  setup(racePhotos(3), trackSpecs(), { state = 'indexed' })
  cancelAtCheck = 1
  runMenu('MenuCull.lua', 'Cull in Conrod, cancelled')
  contains('Stopped. Nothing was sent to Conrod.')
  eq(#requestsWritten('import-'), 0, 'nothing sent')
end)

test('Send my stars and flags with no photos says so', function()
  setup({}, trackSpecs(), { view = 'none' })
  runMenu('MenuSendMarks.lua', 'Send my stars and flags, nothing')
  contains('There are no photos to send. Select photos, or open a folder or a collection.')
end)

test('results for no photo in this folder say so', function()
  setup(racePhotos(2), trackSpecs(), { state = 'done' })
  writeOut('race.json', resultsPackage({ photos = { { path = 'D:\\Photos\\Elsewhere\\IMG_1.CR3', pick = 1 } } }))
  runMenu('MenuGetResults.lua', 'Get results, no match')
  contains('Conrod has no results for the photos in this folder.')
end)

test('a write that is turned down outside a block is never attempted', function()
  local catalog, photos = (function()
    local ph = racePhotos(2)
    local cat = setup(ph, trackSpecs(), { state = 'done' })
    return cat, ph
  end)()
  writeOut('race.json', resultsPackage({ photos = { { path = racePath(1), pick = 1, rating = 3 } } }))
  local window = openWindow()
  advance(10)
  for _, photo in ipairs(photos) do
    eq(#photo._setLog, 0, 'opening and refreshing the window writes nothing')
  end
  eq(catalog._writeCalls, 0, 'no write block without a press')
  closeWindow(window)
  runMenu('MenuApplyPreset.lua', 'Apply a preset, none waiting')
  runMenu('MenuShowPhoto.lua', 'Show this photo, nothing selected')
  eq(catalog._writeCalls, 0, 'reading and asking never write')
end)

--- Tests: the words ---------------------------------------------------------------------

test('the fixed sentences of the plug-in are recorded for the banned-word check', function()
  setup({}, trackSpecs())
  local Text = useModule('Text')
  currentScreen = 'Sentences in Text.lua'
  local function add(value)
    if type(value) == 'string' then
      record('normal', value)
    elseif type(value) == 'table' then
      for _, inner in pairs(value) do
        add(inner)
      end
    end
  end
  add(Text)
  local kinds = { 'noApp', 'noNews', 'oldNews', 'badNews', 'noView', 'notIn', 'indexed', 'queued',
    'scanning', 'done', 'stopped', 'error' }
  for _, kind in ipairs(kinds) do
    for _, keepers in ipairs({ 0, 1, 2 }) do
      record('normal', Text.stateLine({ kind = kind, done = 1, photos = 2, keepers = keepers, age = '3 days ago' }))
    end
    record('normal', Text.stateLine({ kind = kind, done = 0, photos = 1 }))
    record('normal', Text.nextStep(kind))
  end
  for _, view in ipairs({ { kind = 'folder', name = 'A' }, { kind = 'collection', name = 'B' },
    { kind = 'several' }, { kind = 'library' }, { kind = 'other' }, { kind = 'none' } }) do
    record('normal', Text.folderLine(view))
  end
  for _, number in ipairs({ 0, 1, 2 }) do
    record('normal', Text.selectionLine(number))
    record('normal', Text.onlySelected(number))
    record('normal', Text.culled(number))
    record('normal', Text.marksSent(number))
    record('normal', Text.refused(number))
    record('normal', Text.busy('Get results', number, number))
    record('normal', Text.stoppedByUser(number, number, 'Get results'))
    record('normal', Text.presetDone(number, 'X'))
    record('normal', Text.managerWaiting(number, number, 'just now'))
    record('normal', Text.scanning(number, number))
    record('normal', Text.somethingWrong(Text.stoppedWithChanges))
    record('normal', Text.photosAre(number) .. ' ' .. Text.photosWere(number))
  end
  record('normal', Text.somethingWrong())
  record('normal', Text.presetMissing('A', 'B'))
  record('normal', Text.presetAmbiguous('A', 'B'))
  record('normal', Text.culledFolder())
  for _, seconds in ipairs({ 5, 100, 4000, 100000, 500000 }) do
    record('normal', Text.age(seconds))
  end
  local plan = { picks = 2, rejects = 1, unflagged = 1, stars = 2, starsRemoved = 1, colours = 1,
    keywordPhotos = 2, collectionAdds = 1, collectionName = 'Keepers', kept = 1, others = 1, bad = 1,
    toApply = { 1 }, edited = { 1 }, skipped = { 1 }, presetName = 'X' }
  local all = { stars = true, flags = true, colours = true, keywords = true, collection = true, replace = true }
  plan.notInAlbum = 1
  record('normal', Text.resultsPreview(plan, all))
  plan.notInAlbum = 3
  plan.picks, plan.rejects, plan.unflagged, plan.stars, plan.starsRemoved, plan.colours = 1, 1, 1, 1, 1, 1
  plan.keywordPhotos, plan.collectionAdds, plan.kept, plan.others, plan.bad = 1, 1, 1, 1, 1
  record('normal', Text.resultsPreview(plan, all))
  record('normal', Text.resultsDone({ picks = 2, rejects = 1, stars = 2, colours = 1, keywordPhotos = 1,
    collectionAdds = 3 }, all))
  record('normal', Text.presetPreview({ toApply = { 1 }, edited = { 1 }, skipped = { 1 }, others = { 1 },
    notInAlbum = 1, presetName = 'X' }))
  record('normal', Text.presetPreview({ toApply = { 1, 2 }, edited = { 1, 2 }, skipped = { 1, 2 }, others = { 1, 2 },
    notInAlbum = 3, presetName = 'X' }))
end)

local BANNED = {
  'package', 'packet', 'bridge', 'verdict', 'json', 'sidecar', 'catalog path', 'chunk', 'write access',
  'timeout', 'time out', 'uuid', 'invalid', 'metadata', 'lua', 'stack traceback', 'attempt to', 'lrcat',
  '%.conrod', 'format version', 'check only', 'exception', 'your fault', 'you forgot',
  'you should have', 'you must', '%.done', '%.failed', 'albums%.', 'status\\', 'in\\', 'out\\',
  '%f[%w]nil%f[%W]', '%f[%w]null%f[%W]', '\xE2\x80\x94', '%a:\\', '/home', '%.tmp', 'rawmetadata',
}

local PLURALS = {
  { 'photos', 'photo' }, { 'keepers', 'keeper' }, { 'picks', 'pick' }, { 'minutes', 'minute' },
  { 'hours', 'hour' }, { 'days', 'day' }, { 'presets', 'preset' }, { 'videos', 'video' },
}

local function isExempt(entry)
  return entry.zone == 'details' or entry.zone == 'troubleshooting'
end

test('no text a photographer reads uses a banned word, a path, an em dash or a wrong plural', function()
  check(#allShown > 300, 'enough texts were recorded to mean something, got ' .. #allShown)
  local problems, seen = {}, {}
  for _, entry in ipairs(allShown) do
    if not isExempt(entry) and not seen[entry.text] then
      seen[entry.text] = true
      local lower = entry.text:lower()
      for _, pattern in ipairs(BANNED) do
        if lower:find(pattern) then
          problems[#problems + 1] = string.format('[%s] "%s" in: %s', entry.screen, pattern, entry.text)
        end
      end
      local agreement = {
        { '(%d+) photos? (%a+)', { is = 1, was = 1, has = 1, stays = 1 }, { are = 1, were = 1, have = 1, stay = 1 } },
        { '(%d+) photos? will lose (%a+)', { its = 1 }, { their = 1 } },
        { '(%d+) photos? you already marked (%a+)', { stays = 1 }, { stay = 1 } },
        { '(%d+) photos? from Conrod [%a ]-and (%a+) left', { is = 1 }, { are = 1 } },
        { '(%d+) photos? already (%a+)', { has = 1 }, { have = 1 } },
        { '(%d+) videos? or other files? (%a+)', { is = 1 }, { are = 1 } },
      }
      for _, rule in ipairs(agreement) do
        for number, verb in entry.text:gmatch(rule[1]) do
          if (tonumber(number) == 1 and rule[3][verb]) or (tonumber(number) ~= 1 and rule[2][verb]) then
            problems[#problems + 1] = string.format('[%s] "%s ... %s" does not agree: %s',
              entry.screen, number, verb, entry.text)
          end
        end
      end
      for number, word in entry.text:gmatch('(%d+) (%a+)') do
        for _, pair in ipairs(PLURALS) do
          local plural, singular = pair[1], pair[2]
          if tonumber(number) == 1 and word == plural then
            problems[#problems + 1] = string.format('[%s] "%s %s" should be singular: %s',
              entry.screen, number, word, entry.text)
          elseif tonumber(number) ~= 1 and word == singular then
            problems[#problems + 1] = string.format('[%s] "%s %s" should be plural: %s',
              entry.screen, number, word, entry.text)
          end
        end
      end
    end
  end
  check(#problems == 0, #problems .. ' problems:\n' .. table.concat(problems, '\n'))
end)

test('results set and clear custom Metadata fields and populate per-car collections', function()
  local p1 = makePhoto('/shoot/a.CR3', { rating = 0, pick = 0 })
  local p2 = makePhoto('/shoot/b.CR3', { rating = 0, pick = 0 })
  local function attachMeta(photo, initial)
    photo._meta = {}
    for k, v in pairs(initial or {}) do
      photo._meta[k] = v
    end
    function photo:getPropertyForPlugin(plugin, key)
      return self._meta[key]
    end
    function photo:setPropertyForPlugin(plugin, key, value)
      inBlock()
      self._meta[key] = value
    end
  end
  attachMeta(p1, { conrodNumber = '99', conrodDriver = 'Old Driver' })
  attachMeta(p2, { conrodNumber = '88', conrodDriver = 'Stale', conrodTeam = 'Old Team', conrodBurst = '7' })
  setup({ p1, p2 }, trackSpecs(), { state = 'done' })
  local Results = useModule('Results')
  local Catalog = useModule('Catalog')
  local Prefs = useModule('Prefs')
  local ran = false
  run(function()
    local LrTasks = import 'LrTasks'
    LrTasks.startAsyncTask(function()
      local rows = Catalog.read(currentCatalog, { p1, p2 })
      local byPath = Catalog.byPath(rows)
      local info = {
        roots = {},
        data = {
          collection = 'Conrod keepers - Race',
          car_collections = true,
          photos = {
            {
              path = '/shoot/a.CR3',
              rating = 4,
              pick = 1,
              label = 'blue',
              number = '88',
              driver = 'Broc Feeney',
              team = 'Triple Eight',
              burst = 12,
              car_collections = { '#88 Broc Feeney' },
            },
            {
              path = '/shoot/b.CR3',
              pick = -1,
            },
          },
        },
      }
      local opts = Prefs.bringIn()
      eq(opts.carCollections, true, 'carCollections defaults on')
      local plan = Results.plan(info, byPath, opts)
      eq(plan.metaPhotos, 2, 'both photos update or clear metadata')
      eq(plan.carCollectionAdds, 1, 'keeper added to car collection')
      eq(plan.carCollectionNames[1], '#88 Broc Feeney', 'car collection name')
      local res = Results.apply(currentCatalog, plan)
      eq(res.collectionProblem, nil, 'no collection problem')
      eq(p1._meta.conrodNumber, '88', 'number set')
      eq(p1._meta.conrodDriver, 'Broc Feeney', 'driver set')
      eq(p1._meta.conrodTeam, 'Triple Eight', 'team set')
      eq(p1._meta.conrodBurst, '12', 'burst set as string')
      eq(p2._meta.conrodNumber, nil, 'stale number cleared')
      eq(p2._meta.conrodDriver, nil, 'stale driver cleared')
      eq(p2._meta.conrodTeam, nil, 'stale team cleared')
      eq(p2._meta.conrodBurst, nil, 'stale burst cleared')
      -- Verify second pass is a no-op for metadata fields.
      local plan2 = Results.plan(info, byPath, opts)
      eq(plan2.metaPhotos, 0, 'unchanged metadata not rewritten')
      -- Verify Conrod collection set holds both album and per-car collection.
      local set = currentCatalog._collectionSets[1]
      eq(set:getName(), 'Conrod', 'Conrod collection set created')
      local foundCar = false
      for _, col in ipairs(set:getChildCollections()) do
        if col:getName() == '#88 Broc Feeney' then
          foundCar = true
          eq(#col._added, 1, 'car collection has keeper')
          eq(col._added[1], p1, 'correct photo in car collection')
        end
      end
      check(foundCar, '#88 Broc Feeney collection created')
      -- Verify toggle off skips per-car collections.
      opts.carCollections = false
      local planOff = Results.plan(info, byPath, opts)
      eq(planOff.carCollectionAdds, 0, 'carCollections toggle disables per-car collections')
      ran = true
    end)
  end)
  check(ran, 'metadata and car collection task completed')
end)

test('technical words appear only behind Details or in Troubleshooting', function()
  local technical = 0
  for _, entry in ipairs(allShown) do
    if isExempt(entry) then
      technical = technical + 1
    end
  end
  check(technical > 0, 'the technical zones were exercised')
end)

if type(arg) == 'table' and arg[1] == '--texts' and arg[2] then
  local screens, order = {}, {}
  for _, entry in ipairs(allShown) do
    if entry.zone == 'normal' then
      local group = screens[entry.screen]
      if not group then
        group = { seen = {}, list = {} }
        screens[entry.screen] = group
        order[#order + 1] = entry.screen
      end
      if not group.seen[entry.text] then
        group.seen[entry.text] = true
        group.list[#group.list + 1] = entry.text
      end
    end
  end
  local out = { '# Every text the Conrod plug-in showed in the tests, by screen', '' }
  for _, screen in ipairs(order) do
    out[#out + 1] = '## ' .. screen
    out[#out + 1] = ''
    for _, text in ipairs(screens[screen].list) do
      out[#out + 1] = '- ' .. text:gsub('\n', ' / ')
    end
    out[#out + 1] = ''
  end
  local handle = assert(io.open(arg[2], 'wb'))
  handle:write(table.concat(out, '\n'))
  handle:close()
end

print(string.format('%d tests, %d failed', total, failures))
if failures > 0 then
  os.exit(1)
end
os.exit(0)
