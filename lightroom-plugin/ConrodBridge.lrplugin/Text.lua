-- Text.lua -- every sentence the plug-in shows, in one place.
--
-- The rules (from the product, not from the code): a photographer who has
-- never opened a settings file must be able to use every screen first try.
-- So no package, bridge, verdict, JSON, folder path or file name of ours, and
-- no Lua error text. Technical causes go to Details, which is a button, or
-- to the Troubleshooting part of the Plug-in Manager page. Short sentences,
-- no em dashes, "1 photo" and "2 photos".

local Text = {}

--- Counting words -------------------------------------------------------------

local function count(number, one, many)
  if number == 1 then
    return string.format('%d %s', number, one)
  end
  return string.format('%d %s', number, many or (one .. 's'))
end

Text.count = count

function Text.photos(number)
  return count(number, 'photo')
end

function Text.photosAre(number)
  if number == 1 then
    return '1 photo is'
  end
  return string.format('%d photos are', number)
end

function Text.photosWere(number)
  if number == 1 then
    return '1 photo was'
  end
  return string.format('%d photos were', number)
end

function Text.changedPhotos(number)
  return Text.photosWere(number) .. ' changed'
end

function Text.leftPhotos(number)
  if number == 1 then
    return '1 photo was left as it was'
  end
  return string.format('%d photos were left as they were', number)
end

function Text.age(seconds)
  if not seconds or seconds < 0 then
    return nil
  end
  if seconds < 90 then
    return 'just now'
  end
  local minutes = math.floor(seconds / 60)
  if minutes < 60 then
    return count(minutes, 'minute') .. ' ago'
  end
  local hours = math.floor(minutes / 60)
  if hours < 48 then
    return count(hours, 'hour') .. ' ago'
  end
  return count(math.floor(hours / 24), 'day') .. ' ago'
end

--- Names (the same words are used in Conrod) ------------------------------------

Text.name = {
  window = 'Conrod',
  windowItem = 'Open the Conrod window',
  cull = 'Cull in Conrod',
  results = 'Get results',
  resultsItem = 'Get results from Conrod',
  preset = 'Apply a preset',
  presetItem = 'Apply a preset from Conrod',
  show = 'Show this photo in Conrod',
  showItem = 'Show this photo in Conrod',
  send = 'Send my stars and flags to Conrod',
  title = 'Conrod',
}

--- The window -------------------------------------------------------------------

Text.window = {
  includeSub = 'Include subfolders',
  bringIn = 'Bring in from Conrod:',
  stars = 'Stars',
  flags = 'Flags',
  colours = 'Colours',
  keywords = 'Keywords',
  collection = 'Collection',
  carCollections = 'Car collections',
  replace = 'Replace what I set by hand',
  replaceNote = 'Off: stars, flags and colours you set yourself stay as they are.',
  replaceNoteOn = 'On: Conrod\'s stars, flags and colours replace the ones you set yourself.',
  working = 'Working. Please wait.',
  unsupported = 'This version of Lightroom cannot show the Conrod window. '
    .. 'Use the Conrod items in the Plug-in Extras menu instead.',
}

function Text.onlySelected(number)
  if number == 1 then
    return 'Only the selected photo'
  end
  return string.format('Only the %d selected photos', number)
end

function Text.folderLine(view)
  if view.kind == 'folder' then
    return 'Folder: ' .. (view.name or '')
  elseif view.kind == 'collection' then
    return 'Collection: ' .. (view.name or '')
  elseif view.kind == 'several' then
    return 'More than one folder or collection is open.'
  elseif view.kind == 'library' then
    return 'The whole library is open.'
  elseif view.kind == 'other' then
    return 'This view is not a folder or a collection.'
  end
  return 'No folder or collection is open.'
end

function Text.selectionLine(number)
  if number == 0 then
    return 'No photos selected.'
  end
  return Text.photos(number) .. ' selected.'
end

--- What Conrod says about this folder -----------------------------------------------

function Text.stateLine(state)
  local kind = state.kind
  if kind == 'noApp' then
    return 'Conrod was not found on this computer.'
  elseif kind == 'noNews' then
    return 'Conrod has not told Lightroom anything yet.'
  elseif kind == 'oldNews' then
    return string.format('The last news from Conrod is %s. It may be out of date.',
      state.age or 'old')
  elseif kind == 'badNews' then
    return 'What Conrod wrote could not be read.'
  elseif kind == 'noView' then
    return 'Open a folder or a collection to start.'
  elseif kind == 'notIn' then
    return 'Not in Conrod yet.'
  elseif kind == 'indexed' then
    return 'In Conrod, ready to start.'
  elseif kind == 'queued' then
    return 'In Conrod, waiting for its turn.'
  elseif kind == 'scanning' then
    return string.format('Conrod is working: %d of %s.',
      state.done or 0, Text.photos(state.photos or 0))
  elseif kind == 'done' then
    if state.keepers then
      return string.format('Conrod has finished. %s ready.',
        count(state.keepers, 'keeper is', 'keepers are'))
    end
    return 'Conrod has finished. The results are ready.'
  elseif kind == 'stopped' then
    return string.format('Conrod stopped at %d of %s.',
      state.done or 0, Text.photos(state.photos or 0))
  elseif kind == 'error' then
    return 'Conrod could not finish this folder.'
  end
  return ''
end

function Text.nextStep(kind)
  if kind == 'noApp' or kind == 'noNews' or kind == 'badNews' then
    return 'Open Conrod once, then try again.'
  elseif kind == 'oldNews' then
    return 'Open Conrod so it can say how things are now.'
  elseif kind == 'noView' then
    return ''
  elseif kind == 'notIn' then
    return 'Next: press ' .. Text.name.cull .. '.'
  elseif kind == 'indexed' then
    return 'Next: press Start in Conrod.'
  elseif kind == 'queued' or kind == 'scanning' then
    return 'Next: wait for Conrod. This window updates by itself.'
  elseif kind == 'done' then
    return 'Next: press ' .. Text.name.results .. '.'
  elseif kind == 'stopped' then
    return 'Next: open Conrod and press Start to carry on.'
  elseif kind == 'error' then
    return 'Next: open Conrod to see what went wrong.'
  end
  return ''
end

--- Why a button cannot be used -------------------------------------------------------

Text.why = {
  noView = 'Open a folder or a collection to use Conrod.',
  noApp = 'Open Conrod once, then try again.',
  tooOld = 'Conrod needs an update before it can work with Lightroom like this.',
  noSelection = 'Select a photo first.',
  notIn = 'This folder is not in Conrod yet.',
  notFinished = 'Results are ready when Conrod has finished this folder.',
  scanning = 'Conrod is still working on this folder.',
  noNews = 'Conrod has not said anything about this folder yet.',
  oldNews = 'What Conrod last said is too old. Open Conrod once, then try again.',
  badNews = 'What Conrod wrote could not be read. Open Conrod once, then try again.',
  noPreset = 'No preset from Conrod is waiting for this folder.',
  noPresetSupport = 'This version of Lightroom cannot apply presets from Conrod.',
  busy = 'Working. Please wait.',
}

--- Conrod and the folder it shares with Lightroom -----------------------------------------

Text.app = {
  notFound = 'Conrod was not found on this computer. Open Conrod once, then try again.',
  tooOld = 'Conrod needs an update before it can work with Lightroom like this. '
    .. 'Update Conrod, then try again.',
  noHome = 'Lightroom did not say where your user folder is, so Conrod cannot be '
    .. 'reached. Nothing was changed.',
  cannotStart = 'Conrod could not be started. Open it yourself, then try again.',
  cannotStartSaved = 'Conrod could not be started. Your request is saved. '
    .. 'Open Conrod yourself and it will pick it up.',
  cannotSend = 'Conrod could not be reached. Nothing was sent.',
}

--- Cull in Conrod ----------------------------------------------------------------------

function Text.culled(number)
  return string.format('%s sent to Conrod. In Conrod, press Start. '
    .. 'Come back here and press %s when it has finished.',
    Text.photos(number), Text.name.results)
end

function Text.culledFolder()
  return 'The folder was sent to Conrod. In Conrod, press Start. '
    .. 'Come back here and press ' .. Text.name.results .. ' when it has finished.'
end

-- Sent, but Conrod has finished an album of this folder before: there is no
-- Start to press there, unless Conrod finds new photos and asks.
function Text.culledAgain(number)
  return string.format('%s sent to Conrod, which already has an album of %s. If there are new photos, '
    .. 'Conrod asks before it adds them. Come back here and press %s when you are done there.',
    number and Text.photos(number) or 'The folder was',
    (number == nil or number == 1) and 'it' or 'them', Text.name.results)
end

Text.cull = {
  nothingToSend = 'There are no photos to send to Conrod here.',
  needView = 'Open a folder or a collection first, or select some photos.',
  multipleFolders = 'More than one folder is open. Open one folder, or select the photos you want.',
  cancelled = 'Stopped. Nothing was sent to Conrod.',
}

--- Get results ---------------------------------------------------------------------------

Text.results = {
  title = 'Get results',
  apply = 'Apply',
  cancel = 'Cancel',
  nothingNew = 'There is nothing to change. Lightroom already has these marks.',
  noMatch = 'Conrod has no results for the photos in this folder.',
  needView = 'Open the folder or the collection you culled, then press '
    .. Text.name.results .. '.',
  notIn = 'This folder is not in Conrod yet. Press ' .. Text.name.cull .. ' first.',
  notFinished = 'Conrod has not finished this folder yet. Press ' .. Text.name.results
    .. ' when it has.',
  waiting = 'Waiting for Conrod to send the results.',
  waitingCaption = 'Conrod is preparing the results.',
  timedOut = 'Conrod did not send the results in time. Nothing was changed. '
    .. 'Open Conrod and make sure it is running, then press '
    .. Text.name.results .. ' again.',
  stoppedWaiting = 'Stopped waiting. Nothing was changed.',
  unreadable = 'Conrod\'s results could not be read. Nothing was changed. '
    .. 'Press ' .. Text.name.results .. ' again. If it keeps happening, '
    .. 'send the details to the Conrod team.',
  entryListUnread = 'Conrod could not read your entry list, so the keywords that come from it are missing.',
  older = function(created)
    return string.format('Conrod did not answer. These are the results from %s.',
      Text.when(created))
  end,
  rejectedNote = 'Rejected is only a flag in Lightroom. No photo is deleted.',
  handMarks = 'Marks you set by hand will be replaced.',
}

local MONTHS = { 'Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct',
  'Nov', 'Dec' }

-- A moment as a photographer says it: "29 Dec, 17:18".
function Text.when(seconds)
  local moment = os.date('*t', seconds)
  return string.format('%d %s, %02d:%02d', moment.day, MONTHS[moment.month], moment.hour,
    moment.min)
end

function Text.scanning(done, photos)
  return string.format('Conrod is still working on this folder: %d of %s. '
    .. 'Press %s when it has finished.', done or 0, Text.photos(photos or 0), Text.name.results)
end

-- Album names for a sentence: "A", "A" and "B", "A", "B" and 3 more.
function Text.nameList(names)
  local quoted = {}
  for index, name in ipairs(names) do
    quoted[index] = '"' .. name .. '"'
  end
  if #quoted <= 2 then
    return table.concat(quoted, ' and ')
  end
  return string.format('%s, %s and %d more', quoted[1], quoted[2], #quoted - 2)
end

-- Albums that cannot send results yet (being worked on, or not finished).
function Text.albumsNotReady(names)
  return string.format('Conrod has not finished %s yet, so %s photos are left out.',
    Text.nameList(names), #names == 1 and 'its' or 'their')
end

-- Albums that were asked and did not answer, and have nothing older either.
function Text.albumsSilent(names)
  return string.format('Conrod did not answer for %s, so %s photos are left out.',
    Text.nameList(names), #names == 1 and 'its' or 'their')
end

-- Some of the results are older than the others because Conrod did not
-- answer for these albums.
function Text.resultsOlderFor(names, created)
  return string.format('Conrod did not answer for %s. %s results are from %s.',
    Text.nameList(names), #names == 1 and 'Its' or 'Their', Text.when(created))
end

-- Photos of a collection that no results file speaks for. True however many
-- albums the collection spans, and whether or not they are ready.
function Text.noResultsFor(number)
  return string.format('%s in this collection %s no results from Conrod and %s left alone.',
    Text.photos(number), number == 1 and 'has' or 'have', number == 1 and 'is' or 'are')
end

function Text.notInAlbum(number)
  return string.format('%s in this collection %s not in the folder Conrod worked on and %s left alone.',
    Text.photos(number), number == 1 and 'is' or 'are', number == 1 and 'is' or 'are')
end

function Text.resultsPreview(plan, options)
  local lines = {}
  if options.flags and plan.picks > 0 then
    if plan.picks == 1 then
      lines[#lines + 1] = '1 photo will be flagged as a pick.'
    else
      lines[#lines + 1] = string.format('%d photos will be flagged as picks.', plan.picks)
    end
  end
  if options.flags and plan.rejects > 0 then
    lines[#lines + 1] = string.format('%s will be flagged as rejected.', Text.photos(plan.rejects))
  end
  if options.flags and plan.unflagged > 0 then
    lines[#lines + 1] = string.format('%s will lose %s flag.', Text.photos(plan.unflagged),
      plan.unflagged == 1 and 'its' or 'their')
  end
  if options.stars and plan.stars > 0 then
    lines[#lines + 1] = string.format('%s will get stars.', Text.photos(plan.stars))
  end
  if options.stars and plan.starsRemoved > 0 then
    lines[#lines + 1] = string.format('%s will lose %s stars.', Text.photos(plan.starsRemoved),
      plan.starsRemoved == 1 and 'its' or 'their')
  end
  if options.colours and plan.colours > 0 then
    lines[#lines + 1] = string.format('%s will get a colour.', Text.photos(plan.colours))
  end
  if options.keywords and plan.keywordPhotos > 0 then
    lines[#lines + 1] = string.format('%s will get keywords.', Text.photos(plan.keywordPhotos))
  end
  if options.collection and plan.collectionAdds > 0 and plan.collectionNames
    and #plan.collectionNames == 1 then
    lines[#lines + 1] = string.format('%s will be added to the collection "%s".',
      Text.photos(plan.collectionAdds), plan.collectionNames[1])
  elseif options.collection and plan.collectionAdds > 0 and plan.collectionNames
    and #plan.collectionNames > 1 then
    lines[#lines + 1] = string.format('%s will be added to the collections %s.',
      Text.photos(plan.collectionAdds), Text.nameList(plan.collectionNames))
  end
  if options.carCollections and plan.carCollectionAdds and plan.carCollectionAdds > 0
    and plan.carCollectionNames and #plan.carCollectionNames > 0 then
    lines[#lines + 1] = string.format('%s will be added to %s.',
      Text.photos(plan.carCollectionAdds), count(#plan.carCollectionNames, 'car collection'))
  end
  if plan.metaPhotos and plan.metaPhotos > 0 then
    lines[#lines + 1] = string.format('%s will get car details.', Text.photos(plan.metaPhotos))
  end
  if #lines == 0 then
    lines[#lines + 1] = Text.results.nothingNew
  end
  if plan.kept > 0 then
    if plan.kept == 1 then
      lines[#lines + 1] = '1 photo you already marked stays as it is.'
    else
      lines[#lines + 1] = string.format('%d photos you already marked stay as they are.', plan.kept)
    end
  end
  if plan.others > 0 then
    lines[#lines + 1] = string.format('%s from Conrod %s not in this folder and %s left alone.',
      Text.photos(plan.others), plan.others == 1 and 'is' or 'are',
      plan.others == 1 and 'is' or 'are')
  end
  if plan.noResults and plan.noResults > 0 then
    lines[#lines + 1] = Text.noResultsFor(plan.noResults)
  end
  if plan.notInAlbum and plan.notInAlbum > 0 then
    lines[#lines + 1] = Text.notInAlbum(plan.notInAlbum)
  end
  if plan.bad and plan.bad > 0 then
    lines[#lines + 1] = string.format('%s from Conrod could not be used and %s left alone.',
      Text.photos(plan.bad), plan.bad == 1 and 'is' or 'are')
  end
  if options.replace then
    lines[#lines + 1] = Text.results.handMarks
  end
  if options.flags and plan.rejects > 0 and not options.rejectNoteSeen then
    lines[#lines + 1] = Text.results.rejectedNote
  end
  return table.concat(lines, '\n')
end

-- Said after a change. One Edit > Undo takes back one write block, so the
-- hint says how many presses undo everything.
Text.UNDO_HINT_ENABLED = true

function Text.undoHint(blocks)
  if blocks and blocks > 1 then
    return string.format('To undo, press Ctrl+Z (Cmd+Z on a Mac) %d times.', blocks)
  end
  return 'To undo, press Ctrl+Z (Cmd+Z on a Mac).'
end

function Text.resultsDone(done, options, blocks)
  local parts = {}
  if options.flags and done.picks > 0 then
    parts[#parts + 1] = count(done.picks, 'pick')
  end
  if options.flags and done.rejects > 0 then
    parts[#parts + 1] = string.format('%d rejected', done.rejects)
  end
  if options.stars and done.stars > 0 then
    parts[#parts + 1] = count(done.stars, 'photo', 'photos') .. ' with stars'
  end
  if options.colours and done.colours > 0 then
    parts[#parts + 1] = count(done.colours, 'photo', 'photos') .. ' with a colour'
  end
  if options.keywords and done.keywordPhotos > 0 then
    parts[#parts + 1] = count(done.keywordPhotos, 'photo', 'photos') .. ' with keywords'
  end
  if options.collection and done.collectionAdds > 0 then
    parts[#parts + 1] = string.format('%d in the collection', done.collectionAdds)
  end
  if options.carCollections and done.carCollectionAdds and done.carCollectionAdds > 0 then
    parts[#parts + 1] = string.format('%d in car collections', done.carCollectionAdds)
  end
  if done.metaPhotos and done.metaPhotos > 0 then
    parts[#parts + 1] = count(done.metaPhotos, 'photo', 'photos') .. ' with car details'
  end
  local text = 'Done.'
  if #parts > 0 then
    text = 'Done. ' .. table.concat(parts, ', ') .. '.'
  end
  if Text.UNDO_HINT_ENABLED and blocks and blocks > 0 then
    text = text .. ' ' .. Text.undoHint(blocks)
  end
  return text
end

--- Things that go wrong in Lightroom ----------------------------------------------------------

function Text.busy(button, changed, notChanged)
  if changed and changed > 0 then
    return string.format('Lightroom got busy with something else. %s and %s. '
      .. 'Wait for it to finish, then press %s again.',
      Text.changedPhotos(changed), Text.leftPhotos(notChanged or 0), button)
  end
  return string.format('Lightroom is busy with something else, so nothing was changed. '
    .. 'Wait for it to finish, then press %s again.', button)
end

function Text.stoppedByUser(changed, notChanged, button)
  if changed == 0 then
    return 'Stopped. Nothing was changed.'
  end
  return string.format('Stopped. %s and %s. Press %s again to carry on.',
    Text.changedPhotos(changed), Text.leftPhotos(notChanged), button)
end

function Text.refused(number)
  if number == 1 then
    return 'Lightroom did not accept 1 photo, so it was left as it was.'
  end
  return string.format('Lightroom did not accept %d photos, so they were left as they were.', number)
end

Text.packagesTooNew = 'This plug-in is older than Conrod and cannot read what Conrod sent. '
  .. 'Nothing was changed. Install the plug-in again from Conrod, restart Lightroom, '
  .. 'then try again.'

Text.stoppedWithChanges = 'Some photos were changed before it stopped. '
  .. 'Press the same button again to finish.'

function Text.somethingWrong(changedText)
  if changedText then
    return 'Something went wrong. ' .. changedText
      .. ' If it keeps happening, send the details to the Conrod team.'
  end
  return 'Something went wrong. Nothing was changed. Try again. '
    .. 'If it keeps happening, send the details to the Conrod team.'
end

--- Presets -----------------------------------------------------------------------------------------

Text.preset = {
  title = 'Apply a preset',
  apply = 'Apply',
  none = 'No preset from Conrod is waiting for this folder.',
  needView = 'Open the folder or the collection you culled, then press '
    .. Text.name.preset .. '.',
  unsupported = 'This version of Lightroom cannot apply presets from Conrod. Nothing was changed.',
  unreadable = 'Lightroom\'s presets could not be read, so nothing was changed. '
    .. 'Restart Lightroom and try again.',
  editsUnknown = 'Conrod could not tell which photos already have edits, so nothing was '
    .. 'changed. Try again in a moment.',
  nothing = 'There is nothing to apply. All the photos already have edits, are in other '
    .. 'folders, or are videos. Nothing was changed.',
}

local function presetLabel(name, group)
  if group then
    return string.format('"%s" in the group "%s"', name, group)
  end
  return string.format('"%s"', name)
end

function Text.presetMissing(name, group)
  return string.format('Lightroom does not know the preset %s yet. '
    .. 'Restart Lightroom, or import the preset in Lightroom, then press %s again. '
    .. 'Nothing was changed.', presetLabel(name, group), Text.name.preset)
end

function Text.presetAmbiguous(name, group)
  return string.format('Lightroom has more than one preset called %s. '
    .. 'Rename one of them, then press %s again. Nothing was changed.',
    presetLabel(name, group), Text.name.preset)
end

function Text.presetPreview(plan)
  local lines = {}
  if #plan.toApply > 0 then
    lines[1] = string.format('%s will get the preset "%s".', Text.photos(#plan.toApply),
      plan.presetName)
  end
  if #plan.edited > 0 then
    lines[#lines + 1] = string.format('%s already %s edits and %s left alone.',
      Text.photos(#plan.edited), #plan.edited == 1 and 'has' or 'have',
      #plan.edited == 1 and 'is' or 'are')
  end
  if #plan.others > 0 then
    lines[#lines + 1] = string.format('%s from Conrod %s not in this folder and %s left alone.',
      Text.photos(#plan.others), #plan.others == 1 and 'is' or 'are',
      #plan.others == 1 and 'is' or 'are')
  end
  if plan.notInAlbum and plan.notInAlbum > 0 then
    lines[#lines + 1] = Text.notInAlbum(plan.notInAlbum)
  end
  if #plan.skipped > 0 then
    lines[#lines + 1] = string.format('%s %s left alone.',
      count(#plan.skipped, 'video or other file', 'videos or other files'),
      #plan.skipped == 1 and 'is' or 'are')
  end
  return table.concat(lines, '\n')
end

function Text.presetDone(applied, name, blocks)
  local text = string.format('Done. %s got the preset "%s".', Text.photos(applied), name)
  if Text.UNDO_HINT_ENABLED and blocks and blocks > 0 then
    text = text .. ' ' .. Text.undoHint(blocks)
  end
  return text
end

--- Show a photo, send marks ----------------------------------------------------------------------------

Text.show = {
  needPhoto = 'Select a photo first.',
  sent = 'Sent to Conrod. It will show the photo.',
}

Text.send = {
  needPhotos = 'There are no photos to send. Select photos, or open a folder or a collection.',
  nothing = 'None of these photos could be read, so nothing was sent.',
}

function Text.marksSent(number)
  return string.format('Sent the stars, flags and colours of %s to Conrod.', Text.photos(number))
end

--- Plug-in Manager page --------------------------------------------------------------------------------------

Text.manager = {
  heading = 'Conrod',
  found = 'Conrod was found.',
  notFound = 'Conrod was not found. Open Conrod once, then look here again.',
  tooOld = 'Conrod was found, but it needs an update before it can work with Lightroom like this.',
  nothingWaiting = 'Nothing from Conrod is waiting.',
  troubleshooting = 'Troubleshooting',
  openFolder = 'Open the shared folder',
  chooseConrod = 'Choose Conrod...',
  showWaiting = 'Show what is waiting',
  copyNote = 'If you contact the Conrod team, copy this:',
  chosen = 'Conrod was chosen. Open Conrod once so it can say which version it is.',
  notConrod = 'That is not Conrod. Choose conrod.exe (on a Mac, Conrod.app).',
}

function Text.managerWaiting(results, presets, newestAge)
  local parts = {}
  if results > 0 then
    parts[#parts + 1] = count(results, 'set of results', 'sets of results')
  end
  if presets > 0 then
    parts[#parts + 1] = count(presets, 'preset', 'presets')
  end
  local text = table.concat(parts, ' and ') .. ' waiting.'
  if newestAge then
    text = text .. ' The newest came ' .. newestAge .. '.'
  end
  return text
end

--- Problems that need the Details button ----------------------------------------------------------------------

Text.detailsButton = 'Details'
Text.ok = 'OK'
Text.couldNotStart = 'Conrod could not start. Restart Lightroom and try again. '
  .. 'If it keeps happening, install the plug-in again from Conrod.'

return Text
