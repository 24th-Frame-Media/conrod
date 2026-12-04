/**
 * The browser mock's spelling of a folder path (`?mock=1` in `vite dev` only).
 *
 * Real builds never build a path here: the engine returns the folder the
 * photographer picked (`choose_folder`), and the UI renders that verbatim. The
 * mock has no engine, so it answers with a path written the way this computer
 * writes paths. `navigator.userAgent` alone is not reliable (Chromium's
 * reduced UA says "X11; Linux"), so prefer the explicit platform fields.
 */

/** `windows` or `unix`: how the mock writes paths on this machine. */
export function mockOS(nav = typeof navigator === 'undefined' ? undefined : navigator) {
  const platform = nav?.userAgentData?.platform ?? nav?.platform ?? nav?.userAgent ?? '';
  return /win/i.test(String(platform)) ? 'windows' : 'unix';
}

/** Join parts with the separator the running OS uses; keep a leading `/` or drive letter. */
export function mockJoin(os, ...parts) {
  const sep = os === 'windows' ? '\\' : '/';
  const [first, ...rest] = parts
    .filter((part) => part != null && String(part) !== '')
    .map((part) => String(part));
  const head = first.replace(/[\\/]+$/, '');
  const tail = rest.map((part) => part.replace(/^[\\/]+|[\\/]+$/g, '')).filter(Boolean);
  return [head, ...tail].join(sep);
}

/** The mock photographer's home directory. */
export function mockHome(os) {
  return os === 'windows' ? 'C:\\Users\\you' : '/home/photographer';
}

/** The mock photographer's pictures folder. */
export function mockPictures(os) {
  return mockJoin(os, mockHome(os), 'Pictures');
}

/** What the fake folder picker returns: an album folder that fits the OS. */
export function mockChooserFolder(nav) {
  const os = mockOS(nav);
  return mockJoin(os, mockPictures(os), '2026', '10', 'Challenge Bathurst');
}
