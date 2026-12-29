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

local dialogs, confirmAnswers, confirmPos
local chooserAction, choosePath, propertiesRef, popupTitles
local cancelAtCheck
local currentCatalog, currentFolders, currentPresetByUuid
local presetByUuidCalls, presetFoldersCalls, homePathValue, yieldCalls = nil, nil, nil, 0

local function resetDialogs()
  dialogs = {}
  confirmAnswers = {}
  confirmPos = 1
  chooserAction = 'ok'
  choosePath = nil
  propertiesRef = nil
  popupTitles = {}
  cancelAtCheck = nil
end

local function resetScenario()
  files = {}
  dirs = {}
  addDir(bridgeDir('in'))
  addDir(bridgeDir('out'))
  addDir(bridgeDir('done'))
  addDir(bridgeDir('failed'))
  resetDialogs()
  currentCatalog = nil
  currentFolders = {}
  currentPresetByUuid = {}
  presetByUuidCalls = {}
  presetFoldersCalls = 0
  homePathValue = HOME_ROOT
  yieldCalls = 0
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
  function catalog:getTargetPhotos()
    return self._targetPhotos or {}
  end
  function catalog:getActiveSources()
    return self._activeSources or {}
  end
  function catalog:batchGetRawMetadata(photosArg, keys)
    mayYield()
    local result = {}
    for _, photo in ipairs(photosArg) do
      result[photo] = {}
      for _, key in ipairs(keys or {}) do
        result[photo][key] = photo:getRawMetadata(key)
      end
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

local LrApplication = {
  activeCatalog = function()
    return currentCatalog
  end,
  developPresetByUuid = function(uuid)
    presetByUuidCalls[#presetByUuidCalls + 1] = uuid
    return currentPresetByUuid[uuid]
  end,
  developPresetFolders = function()
    presetFoldersCalls = presetFoldersCalls + 1
    return currentFolders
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

local LrDialogs = {
  message = function(title, text, style)
    mayYield()
    dialogs[#dialogs + 1] =
      { kind = 'message', title = title, text = text, style = style }
  end,
  confirm = function(...)
    mayYield()
    local answer = confirmAnswers[confirmPos] or 'ok'
    confirmPos = confirmPos + 1
    dialogs[#dialogs + 1] = { kind = 'confirm', args = { ... } }
    return answer
  end,
  presentModalDialog = function(spec)
    mayYield()
    dialogs[#dialogs + 1] = {
      kind = 'modal',
      title = spec.title,
      actionVerb = spec.actionVerb,
      otherVerb = spec.otherVerb,
    }
    if choosePath and propertiesRef then
      propertiesRef.choice = choosePath
    end
    return chooserAction
  end,
}

local LrBinding = {
  makePropertyTable = function(context)
    propertiesRef = {}
    return propertiesRef
  end,
}

local LrViewFactory = setmetatable({
  popup_menu = function(self, spec)
    popupTitles = {}
    for _, item in ipairs(spec.items or {}) do
      popupTitles[#popupTitles + 1] = item.title
    end
    return {}
  end,
}, {
  __index = function()
    return function(...)
      return {}
    end
  end,
})

local LrView = {
  osFactory = function()
    return LrViewFactory
  end,
  bind = function(name)
    return {}
  end,
}

local LrProgressScope = function(spec)
  local scope = { _title = spec and spec.title or '', _checks = 0 }
  function scope:isCanceled()
    self._checks = self._checks + 1
    if cancelAtCheck and self._checks >= cancelAtCheck then
      return true
    end
    return false
  end
  function scope:setPortionComplete()
  end
  function scope:setCaption()
  end
  function scope:setIndeterminate()
  end
  function scope:done()
  end
  return scope
end

local stubs = {
  LrApplication = LrApplication,
  LrBinding = LrBinding,
  LrDialogs = LrDialogs,
  LrFileUtils = LrFileUtils,
  LrFunctionContext = {
    callWithContext = function(name, func)
      func({})
    end,
  },
  LrPathUtils = LrPathUtils,
  LrProgressScope = LrProgressScope,
  LrShell = {
    revealInShell = function(path)
    end,
  },
  LrTasks = {
    startAsyncTask = function(func, name)
      local co = coroutine.create(func)
      while true do
        local ok, problem = coroutine.resume(co)
        if not ok then
          error(problem, 0)
        end
        if coroutine.status(co) == 'dead' then
          return
        end
      end
    end,
    pcall = taskPcall,
    yield = function()
      yieldCalls = yieldCalls + 1
      mayYield()
    end,
  },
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

local function allDialogText()
  local parts = {}
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'message' then
      parts[#parts + 1] = tostring(dialog.text)
    elseif dialog.kind == 'confirm' then
      parts[#parts + 1] = tostring(dialog.args[1])
      parts[#parts + 1] = tostring(dialog.args[2])
    elseif dialog.kind == 'modal' then
      parts[#parts + 1] = tostring(dialog.title)
    end
  end
  return table.concat(parts, '\n')
end

local function contains(needle, message)
  local text = allDialogText()
  check(text:find(needle, 1, true) ~= nil,
    (message or 'dialog text') .. ' should contain: ' .. needle
      .. '\n--- dialog text ---\n' .. text)
end

local function containsPattern(pattern, message)
  local text = allDialogText()
  check(text:find(pattern) ~= nil,
    (message or 'dialog text') .. ' should match pattern: ' .. pattern
      .. '\n--- dialog text ---\n' .. text)
end

local function checkNoCritical()
  for _, dialog in ipairs(dialogs) do
    if dialog.kind == 'message' and dialog.style == 'critical' then
      error('unexpected critical dialog: ' .. tostring(dialog.text), 2)
    end
  end
end

local function loadBridge()
  local bridge
  inLrEnv(function()
    bridge = dofile(pluginDir .. '/ConrodBridge.lua')
  end)
  return bridge
end

local function runApply()
  local bridge = loadBridge()
  inLrEnv(function() bridge.applyPackages() end)
  checkNoCritical()
  return bridge
end

local function setup(photos, presetSpecs)
  resetScenario()
  currentCatalog = makeCatalog(photos)
  local folders, presets = buildPresetFolders(presetSpecs)
  currentFolders = folders
  return currentCatalog, presets
end

local function writePackage(name, text)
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

local TRACK = {
  name = 'Track Warm',
  group = 'Racing',
  uuid = 'uuid-track-1',
  file = 'D:\\Presets\\Track Warm.xmp',
}

local function trackSpecs()
  return { TRACK }
end

local function presetPackageText(opts)
  opts = opts or {}
  local preset = opts.preset or TRACK
  return TestJson.encode({
    format = 'conrod.lightroom.bridge',
    version = opts.version or 2,
    kind = opts.kind == nil and 'preset' or opts.kind,
    direction = 'to-lightroom',
    album = { label = opts.album or 'Album A' },
    created_at = '2026-11-19T16:00:00Z',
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

local function verdictPackageText(opts)
  opts = opts or {}
  local package = {
    format = 'conrod.lightroom.bridge',
    version = 1,
    direction = 'to-lightroom',
    album = { label = 'Album A' },
    created_at = '2026-11-19T16:00:00Z',
    producer = { app = 'conrod', version = 'test' },
    photos = opts.photos or {},
  }
  if opts.kind ~= nil then
    package.kind = opts.kind
  end
  if opts.version ~= nil then
    package.version = opts.version
  end
  return TestJson.encode(package)
end

local function manyPhotos(count, prefix)
  local photos, entries = {}, {}
  for index = 1, count do
    local path = string.format('D:\\Photos\\%s_%04d.CR3', prefix, index)
    photos[index] = makePhoto(path)
    entries[index] = { path = path }
  end
  return photos, entries
end

--- Tests --------------------------------------------------------------------------

test('v1 verdict package applies exactly as before, to the master only', function()
  local masterPath = 'D:\\Photos\\IMG_0001.CR3'
  local master = makePhoto(masterPath)
  local copy = makePhoto(masterPath, { virtualCopy = true })
  local other = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = setup({ master, copy, other }, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = masterPath, rating = 5, pick = 1, label = 'green',
        keywords = { 'Conrod keeper' } },
    },
  }))
  runApply()
  eq(master._sets.rating, 5, 'master rating')
  eq(master._sets.pickStatus, 1, 'master pick')
  eq(master._sets.colorNameForLabel, 'green', 'master label')
  eq(#master._keywordsAdded, 1, 'master keywords added')
  eq(master._keywordsAdded[1] and master._keywordsAdded[1]._name,
    'Conrod keeper', 'keyword name')
  eq(next(copy._sets), nil, 'virtual copy sets')
  eq(#copy._keywordsAdded, 0, 'virtual copy keywords')
  eq(#copy._presetCalls, 0, 'virtual copy preset calls')
  eq(#master._presetCalls, 0, 'verdict package must not apply a preset')
  eq(catalog._findPhotosCalls, 0, 'verdict package must not search')
  eq(catalog._writeNames[1], 'Conrod verdicts', 'undo name')
  contains('Applied 1 photo.', 'verdict result')
  check(inDone('verdicts'), 'verdict package should move to done')
  check(not inOut('verdicts.json'), 'verdict package should leave out')
end)

test('wrong kinds and versions are refused and moved to failed', function()
  local cases = {
    { label = 'version 3 preset',
      text = presetPackageText({ version = 3 }),
      needle = 'newer than this plug-in supports (2)' },
    { label = 'version 2 verdicts kind',
      text = presetPackageText({ kind = 'verdicts' }),
      needle = 'must have kind "preset"' },
    { label = 'version 1 preset kind',
      text = verdictPackageText({ kind = 'preset' }),
      needle = 'needs package version 2' },
    { label = 'version 1 unknown kind',
      text = verdictPackageText({ kind = 'something' }),
      needle = 'unknown kind' },
    { label = 'version 2 unknown kind',
      text = presetPackageText({ kind = 'something' }),
      needle = 'must have kind "preset"' },
  }
  for _, case in ipairs(cases) do
    local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
    setup({ photo }, trackSpecs())
    writePackage('bad.json', case.text)
    runApply()
    contains(case.needle, case.label)
    eq(#photo._presetCalls, 0, case.label .. ': preset calls')
    eq(next(photo._sets), nil, case.label .. ': verdict sets')
    check(inFailed('bad'), case.label .. ': package should move to failed')
    check(not inOut('bad.json'), case.label .. ': package should leave out')
  end
  -- Version 2 with no kind at all, as raw JSON.
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, trackSpecs())
  writePackage('bad.json', '{"format":"conrod.lightroom.bridge",'
    .. '"version":2,"direction":"to-lightroom","photos":[]}')
  runApply()
  contains('has no kind', 'version 2 without kind')
  check(inFailed('bad'), 'version 2 without kind should move to failed')
end)

test('preset matched by name and group only, package uuid ignored, no verdict fields written', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local catalog, presets = setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', group = 'Racing',
      uuid = 'uuid-track-1', file = TRACK.file },
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 1, pick = 1,
        label = 'red', keywords = { 'must not be added' } },
    },
  }))
  runApply()
  eq(#presetByUuidCalls, 0, 'uuid lookups')
  eq(#photo._presetCalls, 1, 'preset calls')
  eq(photo._presetCalls[1].preset, presets[1], 'preset object applied')
  eq(photo._presetCalls[1].plugin, nil, 'plugin argument stays nil')
  eq(photo._presetCalls[1].amount, nil, 'amount stays at Lightroom default')
  eq(next(photo._sets), nil, 'preset package must not write verdict fields')
  eq(#photo._keywordsAdded, 0, 'preset package must not add keywords')
  eq(catalog._writeNames[1], 'Apply Conrod preset: Track Warm', 'undo name')
  containsPattern('Will get the preset:%s+1', 'preflight count')
  contains('Applied 1 photo.', 'result')
  check(inDone('preset'), 'package should move to done')
end)

test('preset found by exact name and group', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local _, presets = setup({ photo }, {
    { name = 'Track Warm', group = 'Other', uuid = 'uuid-other' },
    TRACK,
  })
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', group = 'Racing', file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  eq(#presetByUuidCalls, 0, 'no uuid in package means no uuid lookup')
  eq(#photo._presetCalls, 1, 'preset calls')
  eq(photo._presetCalls[1].preset, presets[2], 'Racing preset applied')
  check(inDone('preset'), 'package should move to done')
end)

test('a package uuid naming another preset does not redirect the match', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local _, presets = setup({ photo }, {
    TRACK,
    { name = 'Other Preset', group = 'Racing', uuid = 'uuid-other' },
  })
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', group = 'Racing',
      uuid = 'uuid-other', file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  eq(#presetByUuidCalls, 0, 'uuid never looked up')
  eq(#photo._presetCalls, 1, 'preset calls')
  eq(photo._presetCalls[1].preset, presets[1], 'name and group match applied, not the uuid preset')
  check(inDone('preset'), 'package should move to done')
end)

test('two presets with the same name in one group change nothing and leave the package', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, {
    { name = 'Track Warm', uuid = 'uuid-a' },
    { name = 'Track Warm', uuid = 'uuid-b' },
  })
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  contains('More than one preset', 'ambiguous message')
  contains('Restart Lightroom Classic', 'restart advice')
  contains(TRACK.file, 'preset file shown')
  eq(#photo._presetCalls, 0, 'preset calls')
  check(inOut('preset.json'), 'package should stay in out')
  check(not inDone('preset'), 'package must not move to done')
  check(not inFailed('preset'), 'package must not move to failed')
end)

test('missing preset changes nothing and leaves the package waiting', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    preset = { name = 'No Such Preset', group = 'Racing',
      file = 'D:\\Presets\\No Such Preset.xmp' },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  contains('could not find the preset', 'missing message')
  contains('Restart Lightroom Classic', 'restart advice')
  contains('import the preset file', 'import advice')
  contains('D:\\Presets\\No Such Preset.xmp', 'preset file shown')
  contains('Nothing was changed.', 'nothing changed')
  eq(#photo._presetCalls, 0, 'preset calls')
  check(inOut('preset.json'), 'package should stay in out')
  check(not inFailed('preset'), 'package must not move to failed')
end)

test('edited photos are skipped unless include_edited is exactly true', function()
  local edited = makePhoto('D:\\Photos\\IMG_0001.CR3', { edited = true })
  local clean = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = setup({ edited, clean }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3' },
      { path = 'D:\\Photos\\IMG_0002.CR3' },
    },
  }))
  runApply()
  eq(catalog._findPhotosCalls, 1, 'edited search calls')
  eq(catalog._findPhotosArgs.searchDesc.criteria, 'hasAdjustments', 'criteria')
  eq(catalog._findPhotosArgs.searchDesc.operation, 'isTrue', 'operation')
  eq(catalog._findPhotosArgs.searchDesc.value, true, 'search value')
  eq(#edited._presetCalls, 0, 'edited photo must be skipped')
  eq(#clean._presetCalls, 1, 'clean photo applied')
  containsPattern('Skipped because edited:%s+1', 'preflight edited count')
  containsPattern('Will get the preset:%s+1', 'preflight will-get count')
  contains('Applied 1 photo.', 'result')
  check(inDone('preset'), 'package should move to done')
end)

test('include_edited true applies to edited photos without searching', function()
  local edited = makePhoto('D:\\Photos\\IMG_0001.CR3', { edited = true })
  local catalog = setup({ edited }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    includeEdited = true,
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  eq(#edited._presetCalls, 1, 'edited photo applied')
  eq(catalog._findPhotosCalls, 0, 'no edited search when including edited')
  check(inDone('preset'), 'package should move to done')
end)

test('include_edited as a string is not exactly true', function()
  local edited = makePhoto('D:\\Photos\\IMG_0001.CR3', { edited = true })
  local catalog = setup({ edited }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    includeEdited = 'true',
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  eq(#edited._presetCalls, 0, 'edited photo must be skipped')
  eq(catalog._findPhotosCalls, 1, 'edited search still runs')
  contains('Nothing to apply.', 'nothing to apply')
  check(inOut('preset.json'), 'package should stay in out')
end)

test('a failing hasAdjustments search stops everything', function()
  local clean = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local edited = makePhoto('D:\\Photos\\IMG_0002.CR3', { edited = true })
  local catalog = setup({ clean, edited }, trackSpecs())
  catalog._findPhotosError = true
  writePackage('preset.json', presetPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3' },
      { path = 'D:\\Photos\\IMG_0002.CR3' },
    },
  }))
  runApply()
  contains('could not tell which photos already have adjustments',
    'edited search failure message')
  contains('nothing was changed', 'nothing changed')
  eq(#clean._presetCalls, 0, 'clean photo must not be assumed unedited')
  eq(#edited._presetCalls, 0, 'edited photo calls')
  eq(catalog._writeCalls, 0, 'no write blocks')
  check(inOut('preset.json'), 'package should stay in out')
  check(not inDone('preset'), 'package must not move to done')
  check(not inFailed('preset'), 'package must not move to failed')
end)

test('photos missing from the catalog are counted', function()
  local present = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ present }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3' },
      { path = 'D:\\Photos\\IMG_9999.CR3' },
    },
  }))
  runApply()
  containsPattern('Not in this catalog:%s+1', 'missing count')
  eq(#present._presetCalls, 1, 'present photo applied')
  contains('1 package photo is not in this catalog.', 'result missing line')
  check(inDone('preset'), 'package should move to done')
end)

test('videos and invalid entries are counted and skipped', function()
  local video = makePhoto('D:\\Videos\\CLIP_0001.MP4', { video = true })
  local clean = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ video, clean }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = {
      { path = 'D:\\Videos\\CLIP_0001.MP4' },
      {},
      { path = 'D:\\Photos\\IMG_0001.CR3' },
    },
  }))
  chooserAction = 'other'
  runApply()
  containsPattern('Videos or invalid entries:%s+2', 'video and invalid count')
  contains('(video)', 'video listed in details')
  contains('(entry has no path)', 'invalid entry listed in details')
  eq(#clean._presetCalls, 0, 'check only must not apply')
  resetDialogs()
  runApply()
  containsPattern('Videos or invalid entries:%s+2', 'video and invalid count')
  eq(#video._presetCalls, 0, 'video must be skipped')
  eq(#clean._presetCalls, 1, 'clean photo applied')
  check(inDone('preset'), 'package should move to done')
end)

test('check only reports counts and changes nothing', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local catalog = setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  chooserAction = 'other'
  runApply()
  contains('Check only: nothing was changed.', 'check only message')
  containsPattern('Will get the preset:%s+1', 'check only count')
  eq(#photo._presetCalls, 0, 'preset calls')
  eq(catalog._writeCalls, 0, 'no write blocks')
  check(inOut('preset.json'), 'package should stay in out')
end)

test('cancel at the preflight confirm changes nothing', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local catalog = setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  confirmAnswers = { 'cancel' }
  runApply()
  eq(#photo._presetCalls, 0, 'preset calls')
  eq(catalog._writeCalls, 0, 'no write blocks')
  check(inOut('preset.json'), 'package should stay in out')
end)

test('cancel in the middle leaves the package and stops applying', function()
  local photos, entries = manyPhotos(120, 'IMG')
  local catalog = setup(photos, trackSpecs())
  writePackage('preset.json', presetPackageText({ photos = entries }))
  cancelAtCheck = 2
  runApply()
  eq(#photos[50]._presetCalls, 1, 'first chunk applied')
  eq(#photos[51]._presetCalls, 0, 'second chunk not started')
  contains('Stopped: canceled', 'cancel message')
  contains('Applied 50 photos.', 'applied count')
  contains('will skip the photos already done', 're-run advice')
  eq(catalog._writeCalls, 1, 'one write block ran')
  check(inOut('preset.json'), 'package should stay in out')
  check(not inDone('preset'), 'package must not move to done')
end)

test('a chunk failing in the middle is never counted as applied', function()
  local photos, entries = manyPhotos(120, 'IMG')
  local catalog = setup(photos, trackSpecs())
  catalog._failWriteOnCall = 2
  writePackage('preset.json', presetPackageText({ photos = entries }))
  runApply()
  eq(#photos[50]._presetCalls, 1, 'first chunk applied')
  eq(#photos[51]._presetCalls, 0, 'failed chunk rolled back')
  eq(#photos[120]._presetCalls, 0, 'later chunk never attempted')
  contains('Applied 50 photos, 50 failed.', 'exact counts')
  contains('Not attempted: 20 photos.', 'not attempted count')
  eq(catalog._writeCalls, 2, 'two write blocks attempted')
  check(inOut('preset.json'), 'package should stay in out')
  check(not inDone('preset'), 'package must not move to done')
end)

test('one failing photo is counted, the rest apply, and a re-run skips done photos', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local bad = makePhoto('D:\\Photos\\IMG_0002.CR3', { failPreset = true })
  local third = makePhoto('D:\\Photos\\IMG_0003.CR3')
  setup({ first, bad, third }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3' },
      { path = 'D:\\Photos\\IMG_0002.CR3' },
      { path = 'D:\\Photos\\IMG_0003.CR3' },
    },
  }))
  runApply()
  eq(#first._presetCalls, 1, 'first applied')
  eq(#bad._presetCalls, 0, 'refused photo changed nothing')
  check(bad._presetAttempts >= 1, 'bad photo attempted')
  eq(#third._presetCalls, 1, 'third applied')
  contains('Applied 2 photos, 1 failed.', 'exact counts')
  contains('tried again one photo at a time', 'retry is said')
  contains('will skip the photos already done', 're-run advice')
  check(inOut('preset.json'), 'package should stay in out after partial failure')

  -- Re-run: the two done photos now have adjustments, so they are skipped
  -- and only the failed photo is tried again.
  bad._failPreset = false
  resetDialogs()
  runApply()
  eq(#first._presetCalls, 1, 'first not re-applied')
  eq(#third._presetCalls, 1, 'third not re-applied')
  eq(#bad._presetCalls, 1, 'failed photo applied on the re-run')
  contains('Applied 1 photo.', 're-run result')
  check(inDone('preset'), 'package should move to done after clean finish')
end)

test('re-running with include_edited applies the preset again to done photos', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local bad = makePhoto('D:\\Photos\\IMG_0002.CR3', { failPreset = true })
  setup({ first, bad }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    includeEdited = true,
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3' },
      { path = 'D:\\Photos\\IMG_0002.CR3' },
    },
  }))
  runApply()
  contains('Applied 1 photo, 1 failed.', 'first run counts')
  contains('will apply the preset again to every photo, including the photos already done',
    're-run advice for include_edited')

  bad._failPreset = false
  resetDialogs()
  runApply()
  eq(#first._presetCalls, 2, 'done photo gets the preset again')
  eq(#bad._presetCalls, 1, 'failed photo applied on the re-run')
  containsPattern('Will get the preset:%s+2', 're-run will-get count')
  check(inDone('preset'), 'package should move to done after clean finish')
end)

test('non-ASCII preset names and photo paths match exactly', function()
  local path = 'D:\\Données\\café Δawn.CR3'
  local photo = makePhoto(path)
  setup({ photo }, {
    { name = 'Café Δawn Ür', group = 'Racing Ü', uuid = 'uuid-uni' },
  })
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Café Δawn Ür', group = 'Racing Ü',
      uuid = 'uuid-uni' },
    photos = { { path = path } },
  }))
  local catalog = currentCatalog
  runApply()
  eq(#photo._presetCalls, 1, 'preset calls')
  contains('Applied 1 photo.', 'result')
  eq(catalog._writeNames[1], 'Apply Conrod preset: Café Δawn Ür', 'undo name')
  check(inDone('preset'), 'package should move to done')
end)

test('Windows path case and slash differences still match', function()
  local photo = makePhoto('D:\\Photos\\Sub\\IMG_0001.CR3')
  setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = { { path = 'd:/photos/sub/img_0001.cr3' } },
  }))
  runApply()
  eq(#photo._presetCalls, 1, 'preset calls')
  check(inDone('preset'), 'package should move to done')
end)

test('a null group means the folder User Presets', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local _, presets = setup({ photo }, {
    { name = 'Track Warm', group = 'Racing', uuid = 'uuid-racing' },
    { name = 'Track Warm', uuid = 'uuid-user' },
  })
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', group = TestJson.null,
      uuid = TestJson.null, file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  eq(#presetByUuidCalls, 0, 'null uuid must not be looked up')
  eq(#photo._presetCalls, 1, 'preset calls')
  eq(photo._presetCalls[1].preset, presets[2], 'the User Presets preset applied')
  check(inDone('preset'), 'package should move to done')
end)

test('a null group never matches a preset that sits in another group', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  contains('"User Presets"', 'group named')
  contains('could not find the preset', 'not found message')
  eq(#photo._presetCalls, 0, 'preset calls')
  check(inOut('preset.json'), 'package should stay in out')
end)

test('preset packages are labelled in the chooser and in Show pending', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  chooserAction = 'cancel'
  local bridge = runApply()
  eq(#popupTitles, 1, 'chooser items')
  check(popupTitles[1]:find('preset Track Warm', 1, true) ~= nil,
    'chooser should name the preset, got: ' .. tostring(popupTitles[1]))
  contains('Apply verdicts and presets from Conrod', 'chooser title')

  resetDialogs()
  inLrEnv(function() bridge.showPending() end)
  checkNoCritical()
  contains('preset Track Warm', 'pending list')
  contains('1 package pending', 'pending count')
end)

test('preset chunk aborted by a busy Lightroom is not applied and the package stays', function()
  local photos, entries = manyPhotos(120, 'IMG')
  local catalog = setup(photos, trackSpecs())
  catalog._abortWriteOnCall = 2
  writePackage('preset.json', presetPackageText({ photos = entries }))
  runApply()
  eq(#photos[50]._presetCalls, 1, 'first chunk applied')
  eq(#photos[51]._presetCalls, 0, 'aborted chunk not applied')
  eq(#photos[120]._presetCalls, 0, 'later chunk never attempted')
  contains('Applied 50 photos, 50 failed.', 'exact counts')
  contains('Not attempted: 20 photos.', 'not attempted count')
  contains('Lightroom was busy', 'busy message')
  check(inOut('preset.json'), 'package should stay in out')
  check(not inDone('preset'), 'package must not move to done')
end)

test('preset write block returning nil after running still counts as applied', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local second = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = setup({ first, second }, trackSpecs())
  catalog._writeReturnNil = true
  writePackage('preset.json', presetPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3' },
      { path = 'D:\\Photos\\IMG_0002.CR3' },
    },
  }))
  runApply()
  eq(#first._presetCalls, 1, 'first applied')
  eq(#second._presetCalls, 1, 'second applied')
  contains('Applied 2 photos.', 'result')
  check(inDone('preset'), 'package should move to done')
end)

test('verdict write access aborted keeps the package and says Lightroom was busy', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local catalog = setup({ photo }, trackSpecs())
  catalog._abortWriteOnCall = 1
  writePackage('verdicts.json', verdictPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3', rating = 5 } },
  }))
  runApply()
  contains('Lightroom was busy', 'busy message')
  contains('Applied 0 photos.', 'nothing applied')
  eq(next(photo._sets), nil, 'no verdict written')
  check(inOut('verdicts.json'), 'package should stay in out')
  check(not inDone('verdicts'), 'package must not move to done')
end)

test('verdict block that Lightroom ends is undone, then every photo is tried alone', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local second = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = setup({ first, second }, trackSpecs())
  catalog._throwWriteOnCall = 1
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 5 },
      { path = 'D:\\Photos\\IMG_0002.CR3', rating = 4 },
    },
  }))
  runApply()
  eq(catalog._writeCalls, 3, 'one batch then two single photos')
  eq(catalog._writeLog[1].failed, true, 'the batch was ended')
  eq(first._sets.rating, 5, 'first written once, by its own block')
  eq(second._sets.rating, 4, 'second written once, by its own block')
  contains('Applied 2 photos.', 'both counted exactly once')
  contains('tried again one photo at a time', 'retry is said')
  check(inDone('verdicts'), 'package should move to done')
end)

test('verdict blocks that Lightroom keeps ending are never counted as applied', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local second = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = setup({ first, second }, trackSpecs())
  catalog._throwWriteAlways = true
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 5 },
      { path = 'D:\\Photos\\IMG_0002.CR3', rating = 4 },
    },
  }))
  runApply()
  contains('Applied 0 photos, 2 failed.', 'exact counts')
  eq(next(first._sets), nil, 'first unchanged')
  eq(next(second._sets), nil, 'second unchanged')
  check(inOut('verdicts.json'), 'package should stay in out')
  check(not inDone('verdicts'), 'package must not move to done')
end)

test('an unreadable preset folder is reported and changes nothing', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, {
    TRACK,
    { name = 'Broken Preset', group = 'Broken', uuid = 'uuid-broken',
      failPresets = true },
  })
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', group = 'Racing', file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  contains("Lightroom's presets could not be read", 'unreadable message')
  contains('getDevelopPresets failed', 'error detail shown')
  eq(#photo._presetCalls, 0, 'preset calls')
  check(inOut('preset.json'), 'package should stay in out')
  check(not inDone('preset'), 'package must not move to done')
  check(not inFailed('preset'), 'package must not move to failed')
end)

test('verdict package with a failed photo is not moved to done', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local bad = makePhoto('D:\\Photos\\IMG_0002.CR3', { failSets = true })
  setup({ first, bad }, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 5 },
      { path = 'D:\\Photos\\IMG_0002.CR3', rating = 4 },
    },
  }))
  runApply()
  contains('Applied 1 photo, 1 failed.', 'exact counts')
  contains('was not moved to done', 'safety net message')
  check(inOut('verdicts.json'), 'package should stay in out')
  check(not inDone('verdicts'), 'package must not move to done')
end)

--- Part 1 (#65): what real Lightroom does ---------------------------------------

local function allWrites(photo)
  local keys = {}
  for _, entry in ipairs(photo._setLog) do
    keys[#keys + 1] = entry.key .. '=' .. tostring(entry.value)
  end
  return table.concat(keys, ',')
end

test('stand-in: a refused value ends the whole block and undoes it, even inside pcall', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local second = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = makeCatalog({ first, second })
  local ok, problem = pcall(function()
    catalog:withWriteAccessDo('x', function()
      first:setRawMetadata('rating', 4)
      pcall(function() second:setRawMetadata('rating', 0) end)
      first:setRawMetadata('pickStatus', 1)
    end)
  end)
  check(not ok, 'withWriteAccessDo should raise')
  check(tostring(problem):find('Invalid rating: 0', 1, true), 'cause is passed on')
  eq(first._rating, nil, 'first photo is rolled back')
  eq(next(first._sets), nil, 'first photo sets are rolled back')
  check(not pcall(function() first:setRawMetadata('rating', 3) end),
    'a change outside a write block is refused')
end)

test('stand-in: no colour reports gray, no flag reports 0, no stars reports nil', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  eq(photo:getRawMetadata('colorNameForLabel'), 'gray', 'colour')
  eq(photo:getRawMetadata('pickStatus'), 0, 'flag')
  eq(photo:getRawMetadata('rating'), nil, 'stars')
end)

test('unrated photos with rating 0 do not end the batch, the others are written', function()
  local unrated = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local fourStars = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local picked = makePhoto('D:\\Photos\\IMG_0003.CR3')
  local catalog = setup({ unrated, fourStars, picked }, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 0, pick = 0 },
      { path = 'D:\\Photos\\IMG_0002.CR3', rating = 4 },
      { path = 'D:\\Photos\\IMG_0003.CR3', rating = 0, pick = 1, label = 'green' },
    },
  }))
  runApply()
  eq(catalog._writeCalls, 1, 'one batch, no retry needed')
  eq(allWrites(unrated), '', 'unrated photo is not touched')
  eq(allWrites(fourStars), 'rating=4', 'four stars written')
  eq(allWrites(picked), 'pickStatus=1,colorNameForLabel=green', 'rating 0 skipped, rest written')
  contains('Applied 3 photos.', 'all counted')
  check(inDone('verdicts'), 'package should move to done')
end)

test('rating 0 removes stars only with replace on, and only when the photo has stars', function()
  local starred = makePhoto('D:\\Photos\\IMG_0001.CR3', { rating = 3 })
  local unrated = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = setup({ starred, unrated }, trackSpecs())
  writePackage('verdicts.json', TestJson.encode({
    format = 'conrod.lightroom.bridge', version = 1, direction = 'to-lightroom',
    album = { label = 'Album A' }, overwrite = { rating = true },
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 0 },
      { path = 'D:\\Photos\\IMG_0002.CR3', rating = 0 },
    },
  }))
  runApply()
  eq(allWrites(starred), 'rating=nil', 'stars removed with nil, never 0')
  eq(starred._rating, nil, 'photo has no stars now')
  eq(allWrites(unrated), '', 'unrated photo is not touched')
  eq(catalog._writeCalls, 1, 'one batch')

  setup({ makePhoto('D:\\Photos\\IMG_0001.CR3', { rating = 3 }) }, trackSpecs())
  local keep = currentCatalog._photos[1]
  writePackage('verdicts.json', verdictPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3', rating = 0 } },
  }))
  runApply()
  eq(allWrites(keep), '', 'stars set by hand stay when replace is off')
  eq(keep._rating, 3, 'still 3 stars')
end)

test('flags: -1, 0 and 1 are accepted, nothing is sent for a flag already set by hand', function()
  local rejected = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local handPick = makePhoto('D:\\Photos\\IMG_0002.CR3', { pick = 1 })
  local replaced = makePhoto('D:\\Photos\\IMG_0003.CR3', { pick = 1 })
  local cleared = makePhoto('D:\\Photos\\IMG_0004.CR3', { pick = 1 })
  setup({ rejected, handPick, replaced, cleared }, trackSpecs())
  writePackage('verdicts.json', TestJson.encode({
    format = 'conrod.lightroom.bridge', version = 1, direction = 'to-lightroom',
    album = { label = 'Album A' }, overwrite = { pick = true },
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', pick = -1 },
      { path = 'D:\\Photos\\IMG_0003.CR3', pick = -1 },
      { path = 'D:\\Photos\\IMG_0004.CR3', pick = 0 },
    },
  }))
  runApply()
  eq(allWrites(rejected), 'pickStatus=-1', 'rejected')
  eq(allWrites(handPick), '', 'not in the package')
  eq(allWrites(replaced), 'pickStatus=-1', 'replaced')
  eq(allWrites(cleared), 'pickStatus=0', 'flag cleared with 0')

  setup({ makePhoto('D:\\Photos\\IMG_0001.CR3', { pick = 1 }) }, trackSpecs())
  local keep = currentCatalog._photos[1]
  writePackage('verdicts.json', verdictPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3', pick = -1 } },
  }))
  runApply()
  eq(allWrites(keep), '', 'a hand pick is kept when replace is off')
end)

test('colours: a photo with no colour (gray) is written, a colour is never cleared', function()
  local plain = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local red = makePhoto('D:\\Photos\\IMG_0002.CR3', { label = 'red' })
  local replaced = makePhoto('D:\\Photos\\IMG_0003.CR3', { label = 'red' })
  local nolabel = makePhoto('D:\\Photos\\IMG_0004.CR3', { label = 'blue' })
  setup({ plain, red, replaced, nolabel }, trackSpecs())
  writePackage('verdicts.json', TestJson.encode({
    format = 'conrod.lightroom.bridge', version = 1, direction = 'to-lightroom',
    album = { label = 'Album A' }, overwrite = { label = true },
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', label = 'green' },
      { path = 'D:\\Photos\\IMG_0003.CR3', label = 'green' },
      { path = 'D:\\Photos\\IMG_0004.CR3', label = TestJson.null, rating = 2 },
    },
  }))
  runApply()
  eq(allWrites(plain), 'colorNameForLabel=green', 'colour written on a gray photo')
  eq(allWrites(replaced), 'colorNameForLabel=green', 'colour replaced')
  eq(allWrites(nolabel), 'rating=2', 'a null colour never clears the colour')
  eq(nolabel._label, 'blue', 'colour stays')

  setup({ makePhoto('D:\\Photos\\IMG_0001.CR3', { label = 'red' }) }, trackSpecs())
  local keep = currentCatalog._photos[1]
  writePackage('verdicts.json', verdictPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3', label = 'green' } },
  }))
  runApply()
  eq(allWrites(keep), '', 'a hand colour is kept when replace is off')
end)

test('one photo Lightroom refuses: its batch is undone, the others are written alone', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local bad = makePhoto('D:\\Photos\\IMG_0002.CR3', { failSets = true })
  local third = makePhoto('D:\\Photos\\IMG_0003.CR3')
  local catalog = setup({ first, bad, third }, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 5 },
      { path = 'D:\\Photos\\IMG_0002.CR3', rating = 4 },
      { path = 'D:\\Photos\\IMG_0003.CR3', rating = 3 },
    },
  }))
  runApply()
  eq(catalog._writeCalls, 4, 'one batch, then three single photos')
  eq(catalog._writeLog[1].failed, true, 'the batch was ended')
  eq(catalog._writeLog[1].touched, 3, 'Lightroom reports the refusal only at the end of the batch')
  eq(first._rating, 5, 'first written')
  eq(third._rating, 3, 'third written')
  eq(bad._rating, nil, 'refused photo unchanged')
  contains('Applied 2 photos, 1 failed.', 'exact counts')
  check(inOut('verdicts.json'), 'package should stay in out')
end)

test('a batch of 120 unrated photos with rating 0 is written without a retry', function()
  local photos, entries = manyPhotos(120, 'IMG')
  for _, entry in ipairs(entries) do
    entry.rating = 0
    entry.pick = 1
  end
  local catalog = setup(photos, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({ photos = entries }))
  runApply()
  eq(catalog._writeCalls, 3, 'three batches of 50, 50 and 20')
  eq(photos[120]._pick, 1, 'last photo flagged')
  contains('Applied 120 photos.', 'all counted')
end)

test('home folder comes from Lightroom, and an unknown home is said plainly', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, trackSpecs())
  homePathValue = nil
  local bridge = loadBridge()
  inLrEnv(function() bridge.applyPackages() end)
  local text = allDialogText()
  check(text:find('where your user folder is', 1, true), 'plain message, got: ' .. text)
  eq(#photo._presetCalls, 0, 'nothing changed')
  for path in pairs(files) do
    check(path:find('catalog', 1, true) == nil, 'nothing written near the catalog: ' .. path)
  end

  homePathValue = '/somewhere/else'
  resetDialogs()
  addDir('/somewhere/else/.conrod/bridge/out')
  files['/somewhere/else/.conrod/bridge/out/preset.json'] = presetPackageText({
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  })
  chooserAction = 'cancel'
  inLrEnv(function() bridge.applyPackages() end)
  eq(#popupTitles, 1, 'packages found under the home Lightroom reports')
end)

test('send flags says 1 flag, not 1 flags, and writes under the reported home', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3', { rating = 3, pick = 1 })
  local catalog = setup({ photo }, trackSpecs())
  catalog._targetPhotos = { photo }
  local bridge = loadBridge()
  inLrEnv(function() bridge.sendFlags() end)
  checkNoCritical()
  contains('Wrote 1 flag (1 picked, 0 rejected, 1 rated)', 'singular')
  local path = anyFileIn(bridgeDir('in'), '', '.json')
  check(path, 'a flags file was written')
  local data = TestJson.decode(files[path])
  eq(data.direction, 'to-conrod', 'direction')
  eq(#data.photos, 1, 'one photo')
  eq(data.photos[1].rating, 3, 'rating sent')
  eq(data.photos[1].pick, 1, 'pick sent')
end)

test('stand-in: a plain pcall around a yielding call fails, LrTasks.pcall works', function()
  local catalog = makeCatalog({})
  local plainOk, plainProblem, taskOk, taskKeyword
  local LrTasks = stubs.LrTasks
  LrTasks.startAsyncTask(function()
    catalog:withWriteAccessDo('x', function()
      plainOk, plainProblem = pcall(function()
        return catalog:createKeyword('plain', {}, true, nil, true)
      end)
    end)
    catalog:withWriteAccessDo('x', function()
      taskOk, taskKeyword = LrTasks.pcall(function()
        return catalog:createKeyword('task', {}, true, nil, true)
      end)
    end)
  end)
  eq(plainOk, false, 'plain pcall should fail')
  check(tostring(plainProblem):find('yield across', 1, true), 'cause: ' .. tostring(plainProblem))
  eq(taskOk, true, 'LrTasks.pcall should work')
  eq(taskKeyword._name, 'task', 'keyword created')
end)

test('stand-in: gray sets a custom label, none and the empty text clear it, label nil is refused', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3', { label = 'red' })
  local catalog = makeCatalog({ photo })
  local function write(key, value)
    return pcall(function()
      catalog:withWriteAccessDo('x', function() photo:setRawMetadata(key, value) end)
    end)
  end
  eq(write('colorNameForLabel', 'gray'), true, 'gray is accepted as a custom label')
  eq(photo:getRawMetadata('colorNameForLabel'), 'white', 'a custom label reads white')
  eq(write('colorNameForLabel', 'none'), true, 'none')
  eq(photo:getRawMetadata('colorNameForLabel'), 'gray', 'none clears the colour')
  eq(write('colorNameForLabel', 'green'), true, 'green')
  eq(write('colorNameForLabel', ''), true, 'empty text')
  eq(photo:getRawMetadata('colorNameForLabel'), 'gray', 'the empty text clears the colour')
  eq(write('colorNameForLabel', 'green'), true, 'green again')
  local ok, problem = write('label', nil)
  eq(ok, false, 'label nil is raised')
  eq(photo:getRawMetadata('colorNameForLabel'), 'green', 'nothing of that block is kept')
end)

test('keywords, stars, flag, colour and collection all land, and no photo is counted as failed', function()
  local photos, entries = manyPhotos(120, 'IMG')
  for index, entry in ipairs(entries) do
    entry.rating = 3
    entry.pick = index % 2 == 0 and 1 or -1
    entry.label = 'green'
    entry.keywords = { 'Conrod keeper', 'Burst ' .. (index % 5) }
  end
  local catalog = setup(photos, trackSpecs())
  writePackage('verdicts.json', TestJson.encode({
    format = 'conrod.lightroom.bridge', version = 1, direction = 'to-lightroom',
    album = { label = 'Album A' }, collection = 'Keepers', photos = entries,
  }))
  runApply()
  contains('Applied 120 photos.', 'all counted, none failed')
  check(not allDialogText():find('failed', 1, true), 'no failure text')
  eq(catalog._writeCalls, 3, 'three batches, no retry')
  for _, photo in ipairs({ photos[1], photos[60], photos[120] }) do
    eq(photo._rating, 3, 'stars')
    eq(photo._label, 'green', 'colour')
    eq(#photo._keywordsAdded, 2, 'both keywords')
  end
  eq(photos[2]._pick, 1, 'flag pick')
  eq(photos[1]._pick, -1, 'flag reject')
  local set = catalog._collectionSets[1]
  eq(set._name, 'Conrod', 'collection set made once')
  eq(#catalog._collectionSets, 1, 'one set only')
  eq(#set._children, 1, 'one collection only')
  eq(#set._children[1]._added, 60, 'picked photos in the collection')
  eq(set._children[1]._name, 'Keepers', 'collection name')
  eq(catalog._keywords['Conrod keeper']._name, 'Conrod keeper', 'keyword created once')
  check(inDone('verdicts'), 'package should move to done')
end)

test('a smart collection named Conrod is not used as our collection set', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local catalog = setup({ photo }, trackSpecs())
  catalog._smartSet = { getName = function() return 'Conrod' end,
    isSmartCollection = function() return true end }
  writePackage('verdicts.json', TestJson.encode({
    format = 'conrod.lightroom.bridge', version = 1, direction = 'to-lightroom',
    album = { label = 'Album A' }, collection = 'Keepers',
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3', pick = 1 } },
  }))
  runApply()
  eq(#catalog._collectionSets, 1, 'our own set was made')
  eq(#catalog._collectionSets[1]._children[1]._added, 1, 'photo in our collection')
  contains('Applied 1 photo.', 'applied')
end)

test('a keyword made in a batch Lightroom undid is made again, not reused', function()
  local first = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local second = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local catalog = setup({ first, second }, trackSpecs())
  catalog._throwWriteOnCall = 1
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', keywords = { 'Conrod keeper' } },
      { path = 'D:\\Photos\\IMG_0002.CR3', keywords = { 'Conrod keeper' } },
    },
  }))
  runApply()
  eq(#first._keywordsAdded, 1, 'first keyword')
  eq(#second._keywordsAdded, 1, 'second keyword')
  eq(first._keywordsAdded[1], catalog._keywords['Conrod keeper'], 'the keyword that exists')
  contains('Applied 2 photos.', 'both applied')
end)

test('a custom label counts as a colour set by hand, and is kept unless replace is on', function()
  local custom = makePhoto('D:\\Photos\\IMG_0001.CR3', { customLabel = true })
  local plain = makePhoto('D:\\Photos\\IMG_0002.CR3')
  setup({ custom, plain }, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', label = 'green' },
      { path = 'D:\\Photos\\IMG_0002.CR3', label = 'green' },
    },
  }))
  runApply()
  eq(allWrites(custom), '', 'custom label kept')
  eq(allWrites(plain), 'colorNameForLabel=green', 'plain photo coloured')
end)

test('no colour text other than the five names is ever sent to Lightroom', function()
  local photos = {}
  local entries = {}
  for index, label in ipairs({ 'red', 'yellow', 'green', 'blue', 'purple', 'GREEN', 'Blue' }) do
    photos[index] = makePhoto('D:\\Photos\\IMG_000' .. index .. '.CR3')
    entries[index] = { path = 'D:\\Photos\\IMG_000' .. index .. '.CR3', label = label }
  end
  for index, label in ipairs({ 'gray', 'grey', 'none', '', 'white', 'orange' }) do
    local path = 'D:\\Photos\\BAD_000' .. index .. '.CR3'
    photos[#photos + 1] = makePhoto(path)
    entries[#entries + 1] = { path = path, label = label, rating = 2 }
  end
  local catalog = setup(photos, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({ photos = entries }))
  runApply()
  eq(catalog._writeCalls, 1, 'no batch was ended')
  for index = 1, 5 do
    eq(photos[index]._label, entries[index].label, 'colour ' .. index)
  end
  eq(photos[6]._label, 'green', 'upper case folded')
  for index = 8, #photos do
    eq(allWrites(photos[index]), '', 'photo with a bad colour is skipped whole: ' .. index)
  end
  contains('Applied 7 photos.', 'only the valid ones')
  contains('6 entries were skipped', 'the rest counted')
end)

test('values Lightroom would refuse never reach it, and the rest of the batch is written', function()
  local good = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local tooMany = makePhoto('D:\\Photos\\IMG_0002.CR3')
  local fraction = makePhoto('D:\\Photos\\IMG_0003.CR3')
  local badPick = makePhoto('D:\\Photos\\IMG_0004.CR3')
  local catalog = setup({ good, tooMany, fraction, badPick }, trackSpecs())
  writePackage('verdicts.json', verdictPackageText({
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 5 },
      { path = 'D:\\Photos\\IMG_0002.CR3', rating = 6 },
      { path = 'D:\\Photos\\IMG_0003.CR3', rating = 2.5 },
      { path = 'D:\\Photos\\IMG_0004.CR3', pick = 2 },
    },
  }))
  runApply()
  eq(catalog._writeCalls, 1, 'one batch, no retry')
  eq(good._rating, 5, 'good photo written')
  eq(tooMany._rating, nil, 'rating 6 not sent')
  eq(fraction._rating, nil, 'rating 2.5 not sent')
  eq(badPick._pick, nil, 'pick 2 not sent')
  contains('Applied 1 photo.', 'one applied')
  contains('3 entries were skipped', 'three skipped')
end)

local function luaFilesOfPlugin()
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

test('every plug-in file loads in the Lightroom environment', function()
  local names = luaFilesOfPlugin()
  check(#names >= 8, 'found the plug-in files, got ' .. #names)
  for _, name in ipairs(names) do
    setup({}, trackSpecs())
    local chunk, loadProblem = loadfile(pluginDir .. '/' .. name)
    check(chunk, name .. ' does not compile: ' .. tostring(loadProblem))
    local ok, problem = pcall(inLrEnv, chunk)
    check(ok, name .. ' fails to load or run in Lightroom: ' .. tostring(problem))
    checkNoCritical()
  end
end)

test('no plug-in file mentions a function Lightroom does not have', function()
  local banned = { 'os%.getenv', 'os%.difftime', 'os%.exit', 'os%.rename',
    'os%.remove', 'os%.execute', 'setfenv', '[^%w_%.:]print%s*%(' }
  for _, name in ipairs(luaFilesOfPlugin()) do
    local handle = io.open(pluginDir .. '/' .. name, 'rb')
    local code = handle:read('*a')
    handle:close()
    code = code:gsub('%-%-[^\n]*', '')
    for _, pattern in ipairs(banned) do
      check(not code:find(pattern), name .. ' uses ' .. pattern)
    end
  end
end)

test('the preset search never asks Lightroom for a preset by its own id', function()
  local handle = io.open(pluginDir .. '/ConrodBridge.lua', 'rb')
  local code = handle:read('*a')
  handle:close()
  check(not code:find('developPresetByUuid', 1, true), 'by-uuid lookup is gone')
  check(not code:find('getUuid', 1, true), 'getUuid is not used')
end)

print(string.format('%d tests, %d failed', total, failures))
if failures > 0 then
  os.exit(1)
end
os.exit(0)
