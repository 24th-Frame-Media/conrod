-- Manager.lua -- the Conrod part of the Plug-in Manager page.
--
-- The top shows only what a photographer needs: whether Conrod was found and
-- whether anything is waiting. Everything technical sits under
-- Troubleshooting: the folder Lightroom and Conrod share, the versions, a
-- button to choose Conrod by hand, a button to show what is waiting, and a
-- box with all of it, ready to copy for a bug report.

local use = ...
local LrApplication = import 'LrApplication'
local LrBinding = import 'LrBinding'
local LrDialogs = import 'LrDialogs'
local LrShell = import 'LrShell'
local LrTasks = import 'LrTasks'
local LrView = import 'LrView'
local Actions = use 'Actions'
local App = use 'App'
local Paths = use 'Paths'
local Prefs = use 'Prefs'
local Requests = use 'Requests'
local Text = use 'Text'
local Util = use 'Util'

local Manager = {}

local function waitingLines(list)
  local lines = {}
  for _, info in ipairs(list) do
    local kind = info.isPreset and 'preset' or 'results'
    if info.error then
      kind = 'unreadable'
    end
    lines[#lines + 1] = string.format('%s, %s, %s, %s', info.label or info.name, kind,
      Text.photos(info.count or 0), Text.age(os.time() - (info.created or 0)) or 'age unknown')
  end
  return lines
end

local function describe()
  local info = App.info()
  local folders = Paths.folders()
  local list = Actions.waiting()
  local results, presets, newest = 0, 0, nil
  for _, item in ipairs(list) do
    if item.isPreset then
      presets = presets + 1
    elseif item.data then
      results = results + 1
    end
    if item.created and item.created > 0 and (not newest or item.created > newest) then
      newest = item.created
    end
  end
  local waiting = Text.manager.nothingWaiting
  if results + presets > 0 then
    waiting = Text.managerWaiting(results, presets, newest and Text.age(os.time() - newest))
  end
  local details = {
    'Plug-in version: ' .. Requests.PLUGIN_VERSION,
    'Conrod found: ' .. (info.found and 'yes' or 'no'),
    'Conrod program: ' .. tostring(info.exe or '(not known)'),
    'Conrod version: ' .. tostring(info.appVersion or '(not known)'),
    'Conrod bridge version: ' .. tostring(info.bridgeVersion or '(not known)'),
    'Chosen by hand: ' .. (info.chosenByHand and 'yes' or 'no'),
    'Shared folder: ' .. tostring(folders and folders.root or '(Lightroom did not say where home is)'),
  }
  local status = App.status()
  details[#details + 1] = 'Status file: ' .. status.kind
    .. (status.cause and (' (' .. tostring(status.cause) .. ')') or '')
  local okVersion, version = Util.pcall(function() return LrApplication.versionTable() end)
  if okVersion and type(version) == 'table' then
    details[#details + 1] = string.format('Lightroom: %s.%s', tostring(version.major),
      tostring(version.minor))
  end
  for _, line in ipairs(waitingLines(list)) do
    details[#details + 1] = 'Waiting: ' .. line
  end
  local appLine = Text.manager.notFound
  if info.found then
    appLine = Text.manager.found
    if info.appVersion then
      appLine = string.format('Conrod %s was found.', info.appVersion)
    end
    if not App.canRequest(info) then
      appLine = Text.manager.tooOld
    end
  end
  return {
    info = info,
    folders = folders,
    list = list,
    appLine = appLine,
    waitingLine = waiting,
    detailsText = table.concat(details, '\n'),
  }
end

function Manager.sections(factory, props)
  local bind = LrView.bind
  local current = describe()
  local function apply()
    current = describe()
    props.appLine = current.appLine
    props.waitingLine = current.waitingLine
    props.detailsText = current.detailsText
    props.canChoose = not current.info.found
    props.hasFolder = current.folders ~= nil
    props.hasWaiting = #current.list > 0
  end
  apply()

  local function async(name, work)
    return function()
      LrTasks.startAsyncTask(function()
        local ok, problem = Util.pcall(work)
        if not ok then
          LrDialogs.message(Text.name.title, Text.somethingWrong(), 'warning')
        end
      end, name)
    end
  end

  local function chooseConrod()
    local chosen = LrDialogs.runOpenPanel({
      title = Text.manager.chooseConrod,
      canChooseFiles = true,
      canChooseDirectories = rawget(_G, 'MAC_ENV') == true,
      canCreateDirectories = false,
      allowsMultipleSelection = false,
    })
    if type(chosen) ~= 'table' or not chosen[1] then
      return
    end
    if not App.validExe(chosen[1]) then
      LrDialogs.message(Text.name.title, Text.manager.notConrod, 'warning')
      return
    end
    Prefs.set('conrodExe', chosen[1])
    apply()
    LrDialogs.message(Text.name.title, Text.manager.chosen, 'info')
  end

  local function openFolder()
    if current.folders and Paths.ensureDirectory(current.folders.root) then
      LrShell.revealInShell(current.folders.root)
    end
  end

  local function showWaiting()
    apply()
    local lines = waitingLines(current.list)
    LrDialogs.message(Text.manager.showWaiting, table.concat(lines, '\n'), 'info')
  end

  return {
    {
      title = Text.manager.heading,
      bind_to_object = props,
      factory:column {
        spacing = factory:control_spacing(),
        factory:static_text { title = bind 'appLine', width_in_chars = 60 },
        factory:static_text { title = bind 'waitingLine', width_in_chars = 60 },
      },
    },
    {
      title = Text.manager.troubleshooting,
      bind_to_object = props,
      factory:column {
        spacing = factory:control_spacing(),
        factory:row {
          spacing = factory:control_spacing(),
          factory:push_button { title = Text.manager.openFolder, enabled = bind 'hasFolder',
            action = async('open folder', openFolder) },
          factory:push_button { title = Text.manager.showWaiting, enabled = bind 'hasWaiting',
            action = async('show waiting', showWaiting) },
          factory:push_button { title = Text.manager.chooseConrod, visible = bind 'canChoose',
            action = async('choose Conrod', chooseConrod) },
        },
        factory:static_text { title = Text.manager.copyNote },
        factory:edit_field { value = bind 'detailsText', width_in_chars = 60,
          height_in_lines = 8 },
      },
    },
  }
end

return Manager
