// What a failed background task points at, in plain data. The engine sends a
// write failure as "<file path>: <reason>"; the activity list shows the reason
// and offers to open the file's folder. Pure, so node tests can pin the split
// for POSIX paths and Windows drive paths alike.

const IMAGE = /\.(?:cr2|cr3|crw|nef|arw|dng|orf|rw2|raf|tif|tiff|jpg|jpeg|xmp)$/i;

/** `{ path, reason }` from a write failure, or `{ path: '', reason }` when it carries no file. */
export function splitWriteFailure(error) {
  const text = String(error ?? '').trim();
  if (!text) return { path: '', reason: '' };
  const match = /^(.*?\.(?:cr2|cr3|crw|nef|arw|dng|orf|rw2|raf|tif|tiff|jpg|jpeg|xmp))\s*:\s*([\s\S]*)$/i.exec(text);
  if (!match || !IMAGE.test(match[1])) return { path: '', reason: text };
  return { path: match[1].trim(), reason: match[2].trim() };
}

/** The folder that holds a file path, without touching node's path module. */
export function folderOf(path) {
  const value = String(path ?? '');
  const cut = Math.max(value.lastIndexOf('/'), value.lastIndexOf('\\'));
  return cut > 0 ? value.slice(0, cut) : '';
}

/** The album id in a task label such as "Writing metadata · album 6", or null. */
export function jobIdOfTask(task) {
  const match = /\balbum\s+(\d+)\b/i.exec(task?.label ?? '');
  return match ? Number(match[1]) : null;
}
