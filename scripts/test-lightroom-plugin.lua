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

-- The plug-in finds the bridge folder from USERPROFILE/HOME. Point both at
-- the virtual home so a test run can never touch a real bridge folder.
local realGetenv = os.getenv
os.getenv = function(name)
  if name == 'USERPROFILE' or name == 'HOME' then
    return HOME_ROOT
  end
  return realGetenv(name)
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
local presetByUuidCalls, presetFoldersCalls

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
end

--- Lightroom stubs ---------------------------------------------------------------

local function makePhoto(path, opts)
  opts = opts or {}
  local photo = {
    _path = path,
    _isVirtualCopy = opts.virtualCopy or false,
    _isVideo = opts.video or false,
    _rating = opts.rating,
    _pick = opts.pick,
    _label = opts.label,
    _sets = {},
    _keywordsAdded = {},
    _presetCalls = {},
    _edited = opts.edited or false,
    _failPreset = opts.failPreset or false,
    _failSets = opts.failSets or false,
  }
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
      return self._pick
    elseif key == 'colorNameForLabel' then
      return self._label
    elseif key == 'fileName' then
      return leafOf(self._path)
    end
    return nil
  end
  function photo:setRawMetadata(key, value)
    if self._failSets then
      error('setRawMetadata failed (injected)')
    end
    self._sets[key] = value
    if key == 'rating' then
      self._rating = value
    elseif key == 'pickStatus' then
      self._pick = value
    elseif key == 'colorNameForLabel' or key == 'label' then
      self._label = value
    end
  end
  function photo:addKeyword(keyword)
    self._keywordsAdded[#self._keywordsAdded + 1] = keyword
  end
  function photo:applyDevelopPreset(preset, plugin, amount, updateAI)
    self._presetCalls[#self._presetCalls + 1] = {
      preset = preset,
      plugin = plugin,
      amount = amount,
      updateAI = updateAI,
    }
    if self._failPreset then
      error('applyDevelopPreset failed for ' .. self._path)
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
      return self._uuid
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
  }
  function catalog:getAllPhotos()
    return self._photos
  end
  function catalog:batchGetRawMetadata(photosArg, keys)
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
    self._writeCalls = self._writeCalls + 1
    self._writeNames[#self._writeNames + 1] = actionName
    if self._abortWriteOnCall == self._writeCalls then
      return 'aborted'
    end
    if self._failWriteOnCall == self._writeCalls then
      error('write access failed (injected)')
    end
    func()
    if self._throwWriteOnCall == self._writeCalls then
      error('write block failed after running (injected)')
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
    return {}
  end
  function catalog:createCollectionSet(name, parent, canReturnPrior)
    local set = { _name = name }
    function set:getName()
      return self._name
    end
    function set:getChildCollections()
      return {}
    end
    return set
  end
  function catalog:createCollection(name, parent, canReturnPrior)
    local collection = { _name = name, _added = {} }
    function collection:getName()
      return self._name
    end
    function collection:addPhotos(photosArg)
      for _, photo in ipairs(photosArg) do
        self._added[#self._added + 1] = photo
      end
    end
    return collection
  end
  function catalog:createKeyword(name, synonyms, includeOnExport, parent,
    returnExisting)
    local keyword = { _name = name }
    function keyword:getName()
      return self._name
    end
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
  getStandardFilePath = function()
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
  createAllDirectories = function(path)
    addDir(path)
    return true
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
    dialogs[#dialogs + 1] =
      { kind = 'message', title = title, text = text, style = style }
  end,
  confirm = function(...)
    local answer = confirmAnswers[confirmPos] or 'ok'
    confirmPos = confirmPos + 1
    dialogs[#dialogs + 1] = { kind = 'confirm', args = { ... } }
    return answer
  end,
  presentModalDialog = function(spec)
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
      func()
    end,
    pcall = function(func, ...)
      return pcall(func, ...)
    end,
    yield = function()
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
  return dofile(pluginDir .. '/ConrodBridge.lua')
end

local function runApply()
  local bridge = loadBridge()
  bridge.applyPackages()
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
  contains('Applied 1 photos.', 'verdict result')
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

test('preset found by uuid, and preset packages never write verdict fields', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local catalog, presets = setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Wrong Name', group = 'Wrong Group',
      uuid = 'uuid-track-1', file = TRACK.file },
    photos = {
      { path = 'D:\\Photos\\IMG_0001.CR3', rating = 1, pick = 1,
        label = 'red', keywords = { 'must not be added' } },
    },
  }))
  runApply()
  eq(#presetByUuidCalls, 1, 'uuid lookups')
  eq(presetByUuidCalls[1], 'uuid-track-1', 'uuid looked up')
  eq(#photo._presetCalls, 1, 'preset calls')
  eq(photo._presetCalls[1].preset, presets[1], 'preset object applied')
  eq(photo._presetCalls[1].plugin, nil, 'plugin argument stays nil')
  eq(photo._presetCalls[1].amount, nil, 'amount stays at Lightroom default')
  eq(next(photo._sets), nil, 'preset package must not write verdict fields')
  eq(#photo._keywordsAdded, 0, 'preset package must not add keywords')
  eq(catalog._writeNames[1], 'Apply Conrod preset: Track Warm', 'undo name')
  containsPattern('Will get the preset:%s+1', 'preflight count')
  contains('Applied 1 photos.', 'result')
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

test('unknown uuid falls back to name and group', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local _, presets = setup({ photo }, trackSpecs())
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', group = 'Racing',
      uuid = 'uuid-not-there', file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  eq(presetByUuidCalls[1], 'uuid-not-there', 'uuid tried first')
  eq(#photo._presetCalls, 1, 'preset calls')
  eq(photo._presetCalls[1].preset, presets[1], 'preset found by name and group')
  check(inDone('preset'), 'package should move to done')
end)

test('ambiguous name with null group changes nothing and leaves the package', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  setup({ photo }, {
    { name = 'Track Warm', group = 'Racing', uuid = 'uuid-a' },
    { name = 'Track Warm', group = 'Other', uuid = 'uuid-b' },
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
  contains('Applied 1 photos.', 'result')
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
  contains('1 package photos are not in this catalog.', 'result missing line')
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
  eq(#bad._presetCalls, 1, 'bad photo attempted')
  eq(#third._presetCalls, 1, 'third applied')
  contains('Applied 2 photos, 1 failed.', 'exact counts')
  contains('will skip the photos already done', 're-run advice')
  check(inOut('preset.json'), 'package should stay in out after partial failure')

  -- Re-run: the two done photos now have adjustments, so they are skipped
  -- and only the failed photo is tried again.
  bad._failPreset = false
  resetDialogs()
  runApply()
  eq(#first._presetCalls, 1, 'first not re-applied')
  eq(#third._presetCalls, 1, 'third not re-applied')
  eq(#bad._presetCalls, 2, 'failed photo retried once')
  contains('Applied 1 photos.', 're-run result')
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
  contains('Applied 1 photos, 1 failed.', 'first run counts')
  contains('will apply the preset again to every photo, including the photos already done',
    're-run advice for include_edited')

  bad._failPreset = false
  resetDialogs()
  runApply()
  eq(#first._presetCalls, 2, 'done photo gets the preset again')
  eq(#bad._presetCalls, 2, 'failed photo retried')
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
  contains('Applied 1 photos.', 'result')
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

test('null uuid and group from Json.lua fall back to a unique name match', function()
  local photo = makePhoto('D:\\Photos\\IMG_0001.CR3')
  local _, presets = setup({ photo }, {
    { name = 'Other Preset', group = 'Racing', uuid = 'uuid-other' },
    { name = 'Track Warm', group = 'Racing', uuid = 'uuid-track-1' },
  })
  writePackage('preset.json', presetPackageText({
    preset = { name = 'Track Warm', group = TestJson.null,
      uuid = TestJson.null, file = TRACK.file },
    photos = { { path = 'D:\\Photos\\IMG_0001.CR3' } },
  }))
  runApply()
  eq(#presetByUuidCalls, 0, 'null uuid must not be looked up')
  eq(#photo._presetCalls, 1, 'preset calls')
  eq(photo._presetCalls[1].preset, presets[2], 'unique name match applied')
  check(inDone('preset'), 'package should move to done')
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
  bridge.showPending()
  checkNoCritical()
  contains('preset Track Warm', 'pending list')
  contains('1 pending package', 'pending count')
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

test('verdict chunk that throws after running is not counted as applied', function()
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
  contains('Applied 0 photos.', 'rolled-back chunk must not count as applied')
  contains('Stopped: write access failed', 'stopped message')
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
  contains('Applied 1 photos, 1 failed.', 'exact counts')
  contains('was not moved to done', 'safety net message')
  check(inOut('verdicts.json'), 'package should stay in out')
  check(not inDone('verdicts'), 'package must not move to done')
end)

print(string.format('%d tests, %d failed', total, failures))
os.getenv = realGetenv
if failures > 0 then
  os.exit(1)
end
os.exit(0)
