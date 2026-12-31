-- Window.lua -- the Conrod window: a floating window that stays open and
-- follows the folder and the selection.
--
-- It shows what Conrod says about the folder in view, in one sentence, and
-- makes the next step the clear one. It refreshes at most every two seconds
-- while it is open, only reads, and stops when it is closed. While a button
-- is working the refresh waits, so reading never gets in the way of writing.

local use = ...
local LrBinding = import 'LrBinding'
local LrDialogs = import 'LrDialogs'
local LrFunctionContext = import 'LrFunctionContext'
local LrTasks = import 'LrTasks'
local LrView = import 'LrView'
local Actions = use 'Actions'
local Prefs = use 'Prefs'
local Runner = use 'Runner'
local Text = use 'Text'
local Ui = use 'Ui'
local Util = use 'Util'

local Window = {}

-- The window never refreshes more often than this, in seconds.
Window.REFRESH_SECONDS = 2
-- How often the refresh loop looks at the clock, in seconds.
Window.TICK = 0.5

local TICKS = { 'stars', 'flags', 'colours', 'keywords', 'collection', 'carCollections' }

function Window.supported()
  return type(LrDialogs.presentFloatingDialog) == 'function'
end

function Window.open(context)
  if not Window.supported() then
    Ui.say(Text.window.unsupported, 'info')
    return
  end

  local factory = LrView.osFactory()
  local bind = LrView.bind
  local props = LrBinding.makePropertyTable(context)
  local state = { busy = false, closed = false, last = nil, cache = {} }
  local lastDescription

  props.folderLine = ''
  props.stateLine = ''
  props.selectionLine = ''
  props.nextLine = ''
  props.hintLine = ''
  props.tipCull = ''
  props.tipResults = ''
  props.tipPreset = ''
  props.tipShow = ''
  props.onlySelectedTitle = ''
  props.showOnlySelected = false
  props.showSubfolders = false
  props.canCull = false
  props.canResults = false
  props.canPreset = false
  props.canShow = false
  props.includeSub = Prefs.get('includeSub') ~= false
  props.onlySelected = false
  props.replace = false
  props.replaceNote = Text.window.replaceNote
  for _, key in ipairs(TICKS) do
    props[key] = Prefs.get(key) ~= false
  end

  -- Ticks are remembered; "replace" is not, it is off at every opening.
  if type(props.addObserver) == 'function' then
    for _, key in ipairs(TICKS) do
      props:addObserver(key, function(_, _, value) Prefs.set(key, value and true or false) end)
    end
    props:addObserver('includeSub', function(_, _, value)
      Prefs.set('includeSub', value and true or false)
    end)
    props:addObserver('replace', function(_, _, value)
      props.replaceNote = value and Text.window.replaceNoteOn or Text.window.replaceNote
    end)
  end

  local function show(description)
    lastDescription = description
    props.folderLine = description.folderLine
    props.stateLine = description.stateLine
    props.selectionLine = description.selectionLine
    props.nextLine = description.nextLine
    props.onlySelectedTitle = description.onlySelectedTitle
    props.showOnlySelected = description.showOnlySelected
    props.showSubfolders = description.showSubfolders
    local idle = not state.busy
    props.hintLine = state.busy and Text.why.busy or description.hintLine
    props.tipCull = description.why.cull or ''
    props.tipResults = description.why.results or ''
    props.tipPreset = description.why.preset or ''
    props.tipShow = description.why.show or ''
    props.canCull = idle and description.can.cull
    props.canResults = idle and description.can.results
    props.canPreset = idle and description.can.preset
    props.canShow = idle and description.can.show
    if not description.showOnlySelected then
      props.onlySelected = false
    end
  end

  local function refresh()
    if state.busy or state.closed then
      return
    end
    state.last = Util.clock()
    local ok, ctx = Util.pcall(Actions.gather, state.cache)
    if not ok then
      props.stateLine = Text.stateLine({ kind = 'badNews' })
      props.hintLine = ''
      return
    end
    show(Actions.describe(ctx))
  end

  local function bringIn()
    local options = Prefs.bringIn()
    for _, key in ipairs(TICKS) do
      options[key] = props[key] and true or false
    end
    options.replace = props.replace and true or false
    return options
  end

  -- Runs a button's work in its own task, with the buttons off meanwhile.
  local function press(name, work)
    return function()
      if state.busy then
        return
      end
      state.busy = true
      LrTasks.startAsyncTask(function()
        if lastDescription then
          show(lastDescription)
        end
        LrFunctionContext.callWithContext(name, function(inner)
          Runner.protect(work, inner)
        end)
        state.busy = false
        state.last = nil
        refresh()
      end, name)
    end
  end

  local contents = factory:column {
    bind_to_object = props,
    spacing = factory:control_spacing(),
    fill_horizontal = 1,
    factory:static_text { title = bind 'folderLine', font = '<system/bold>',
      width_in_chars = 44 },
    factory:static_text { title = bind 'stateLine', width_in_chars = 44 },
    factory:static_text { title = bind 'selectionLine', width_in_chars = 44 },
    factory:static_text { title = bind 'nextLine', font = '<system/bold>',
      width_in_chars = 44 },
    factory:separator { fill_horizontal = 1 },
    factory:checkbox { title = Text.window.includeSub, value = bind 'includeSub',
      visible = bind 'showSubfolders' },
    factory:checkbox { title = bind 'onlySelectedTitle', value = bind 'onlySelected',
      visible = bind 'showOnlySelected' },
    factory:push_button {
      title = Text.name.cull,
      enabled = bind 'canCull',
      tooltip = bind 'tipCull',
      action = press(Text.name.cull, function(inner)
        Actions.cull(inner, {
          includeSub = props.includeSub and true or false,
          onlySelected = props.onlySelected and true or false,
        })
      end),
    },
    factory:separator { fill_horizontal = 1 },
    factory:static_text { title = Text.window.bringIn },
    factory:row {
      factory:checkbox { title = Text.window.stars, value = bind 'stars' },
      factory:checkbox { title = Text.window.flags, value = bind 'flags' },
      factory:checkbox { title = Text.window.colours, value = bind 'colours' },
    },
    factory:row {
      factory:checkbox { title = Text.window.keywords, value = bind 'keywords' },
      factory:checkbox { title = Text.window.collection, value = bind 'collection' },
      factory:checkbox { title = Text.window.carCollections, value = bind 'carCollections' },
    },
    factory:checkbox { title = Text.window.replace, value = bind 'replace' },
    factory:static_text { title = bind 'replaceNote', width_in_chars = 44 },
    factory:push_button {
      title = Text.name.results,
      enabled = bind 'canResults',
      tooltip = bind 'tipResults',
      action = press(Text.name.results, function(inner)
        Actions.getResults(inner, { bringIn = bringIn() })
      end),
    },
    factory:push_button {
      title = Text.name.preset,
      enabled = bind 'canPreset',
      tooltip = bind 'tipPreset',
      action = press(Text.name.preset, function(inner) Actions.applyPreset(inner) end),
    },
    factory:push_button {
      title = Text.name.show,
      enabled = bind 'canShow',
      tooltip = bind 'tipShow',
      action = press(Text.name.show, function(inner) Actions.showPhoto(inner) end),
    },
    factory:static_text { title = bind 'hintLine', width_in_chars = 44 },
  }

  local function closed()
    state.closed = true
  end

  -- Lightroom older than the floating window has nothing to open.
  if type(LrDialogs.presentFloatingDialog) ~= 'function' then
    Ui.say(Text.window.unsupported, 'info')
    return
  end

  refresh()

  -- The refresh loop ends when the window closes, which is when
  -- presentFloatingDialog returns. A change in the Library is picked up by
  -- the next refresh, never sooner than the refresh spacing allows.
  LrTasks.startAsyncTask(function()
    while not state.closed do
      local now = Util.clock()
      if not state.busy and (state.last == nil or now - state.last >= Window.REFRESH_SECONDS) then
        refresh()
      end
      Util.sleep(Window.TICK)
    end
  end, 'Conrod window')

  LrDialogs.presentFloatingDialog(_PLUGIN, {
    title = Text.name.window,
    contents = contents,
    blockTask = true,
    save_frame = 'ConrodWindow',
    windowWillClose = closed,
  })
  state.closed = true
end

return Window
