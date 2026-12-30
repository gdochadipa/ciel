import { constants } from 'node:fs';
import { lstat, open, realpath } from 'node:fs/promises';
import { dirname, isAbsolute, relative, resolve, sep } from 'node:path';

function unsafe(): never { throw new Error('PERMISSION_UNSAFE_KEY'); }
function contains(parent: string, path: string): boolean {
  const child = relative(parent, path);
  return child === '' || (child !== '..' && !child.startsWith(`..${sep}`) && !isAbsolute(child));
}
async function checkParents(path: string): Promise<void> {
  let parent = dirname(path);
  for (let depth = 0; depth < 64; depth++) {
    const meta = await lstat(parent);
    const stickyRoot = meta.uid === 0 && (meta.mode & 0o1000) !== 0;
    if (!meta.isDirectory() || (meta.uid !== 0 && meta.uid !== process.getuid?.())
        || ((meta.mode & 0o022) !== 0 && !stickyRoot)) unsafe();
    if (parent === dirname(parent)) return;
    parent = dirname(parent);
  }
  unsafe();
}
/** Native startup only. A private key must be outside every known agent workspace. */
export async function readPermissionKey(path: string, workspaces: string[]): Promise<string> {
  try {
    if (typeof process.getuid !== 'function' || !isAbsolute(path) || resolve(path) !== path || workspaces.length === 0) unsafe();
    const roots = await Promise.all(workspaces.map(workspace => realpath(workspace)));
    if (roots.some(workspace => contains(workspace, path))) unsafe();
    await checkParents(path);
    const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    try {
      const meta = await file.stat();
      if (!meta.isFile() || meta.uid !== process.getuid() || meta.nlink !== 1
          || (meta.mode & 0o7777) !== 0o600 || meta.size < 64 || meta.size > 65) unsafe();
      const bytes = Buffer.alloc(66);
      const read = await file.read(bytes, 0, bytes.length, 0);
      const key = bytes.subarray(0, read.bytesRead).toString('utf8');
      if (!/^[a-f0-9]{64}\n?$/u.test(key)) unsafe();
      const current = await lstat(path);
      await checkParents(path);
      if (current.ino !== meta.ino || current.dev !== meta.dev || !current.isFile()) unsafe();
      return key.trimEnd();
    } finally { await file.close(); }
  } catch { return unsafe(); }
}
