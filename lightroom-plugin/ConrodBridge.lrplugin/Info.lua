-- Conrod -- Lightroom Classic plug-in manifest.
--
-- Everything this plug-in uses is available in SDK 6.0, which is also the
-- oldest Lightroom Classic (then Photoshop Lightroom) version it supports.
-- Keeping the target at 6.0 means the same bundle runs on current Lightroom
-- Classic releases. Anything newer is checked for before it is used.
--
-- The folder is still called ConrodBridge.lrplugin and the identifier is
-- unchanged, so an update replaces the old plug-in instead of adding a second.
return {
  LrSdkVersion = 6.0,
  LrSdkMinimumVersion = 6.0,

  LrToolkitIdentifier = 'com.conrod.bridge',
  LrPluginName = 'Conrod',

  LrPluginInfoProvider = 'PluginInfo.lua',
  LrMetadataProvider = 'Metadata.lua',

  VERSION = {
    major = 2,
    minor = 0,
    revision = 0,
    build = 1,
  },

  LrLibraryMenuItems = {
    { title = 'Open the Conrod window', file = 'MenuWindow.lua' },
    { title = 'Cull in Conrod', file = 'MenuCull.lua' },
    { title = 'Get results from Conrod', file = 'MenuGetResults.lua' },
    { title = 'Apply a preset from Conrod', file = 'MenuApplyPreset.lua' },
    { title = 'Show this photo in Conrod', file = 'MenuShowPhoto.lua' },
    { title = 'Send my stars and flags to Conrod', file = 'MenuSendMarks.lua' },
  },
}
