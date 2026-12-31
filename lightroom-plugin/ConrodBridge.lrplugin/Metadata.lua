-- Metadata.lua -- custom metadata fields Conrod adds to Lightroom's Metadata
-- panel so car numbers, drivers, teams and bursts can be searched, filtered and
-- used in smart collections.

return {
  metadataFieldsForPhotos = {
    {
      id = 'conrodNumber',
      title = 'Car number',
      dataType = 'string',
      searchable = true,
      browsable = true,
      version = 1,
    },
    {
      id = 'conrodDriver',
      title = 'Driver',
      dataType = 'string',
      searchable = true,
      browsable = true,
      version = 1,
    },
    {
      id = 'conrodTeam',
      title = 'Team',
      dataType = 'string',
      searchable = true,
      browsable = true,
      version = 1,
    },
    {
      id = 'conrodBurst',
      title = 'Burst',
      dataType = 'string',
      searchable = true,
      browsable = true,
      version = 1,
    },
  },

  schemaVersion = 1,
}
