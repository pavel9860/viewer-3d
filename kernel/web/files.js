// Local file access (T1.5): a dropped folder, a <input webkitdirectory>, a File System Access directory handle or a list
// of files become `entries` = [{path, file}] (file: a Blob/File; nothing is read or uploaded until a decoder asks).
// The decode worker reads them synchronously (FileReaderSync) through `makeResolvers` in pool-worker.js.

const norm = (p) => p.replace(/\\/g, '/').replace(/^\.?\//, '');

/** <input type=file multiple webkitdirectory>: paths from webkitRelativePath (without the top folder's own name kept) */
export function fromFileList(list) {
  return [...list].map((f) => ({ path: norm(f.webkitRelativePath || f.name), file: f }));
}

/** DataTransfer of a drop: files and folders (recursive, through webkitGetAsEntry) */
export async function fromDrop(dt) {
  const out = [];
  const walk = async (entry, prefix) => {
    if (entry.isFile) out.push({ path: norm(prefix + entry.name), file: await new Promise((res, rej) => entry.file(res, rej)) });
    else if (entry.isDirectory) {
      const rd = entry.createReader();
      for (;;) {  // readEntries returns batches until empty
        const batch = await new Promise((res, rej) => rd.readEntries(res, rej));
        if (!batch.length) break;
        for (const e of batch) await walk(e, prefix + entry.name + '/');
      }
    }
  };
  const roots = [...dt.items].map((i) => i.webkitGetAsEntry?.()).filter(Boolean);
  if (roots.length) for (const r of roots) await walk(r, '');
  else for (const f of dt.files) out.push({ path: norm(f.name), file: f });
  return out;
}

/** window.showDirectoryPicker() handle (File System Access API) */
export async function fromDirectoryHandle(handle, prefix = '') {
  const out = [];
  for await (const [name, h] of handle.entries()) {
    if (h.kind === 'file') out.push({ path: norm(prefix + name), file: await h.getFile() });
    else out.push(...(await fromDirectoryHandle(h, prefix + name + '/')));
  }
  return out;
}

/** open a folder with the best API available: the picker where it exists, else the caller's <input webkitdirectory> */
export async function pickFolder(input) {
  if (self.showDirectoryPicker) {
    try { return await fromDirectoryHandle(await self.showDirectoryPicker()); }
    catch (e) { if (e?.name === 'AbortError') return null; throw e; }  // the user closed the picker
  }
  return new Promise((res) => {
    input.onchange = () => res(input.files.length ? fromFileList(input.files) : null);
    input.oncancel = () => res(null);
    input.value = '';
    input.click();
  });
}

/** wire a drop zone, a button and a hidden <input webkitdirectory> to `onEntries(entries)`; errors go to `onError` */
export function mountOpen({ drop, button, input, onEntries, onError = console.error, onHover = () => {} }) {
  const run = async (f) => { try { const e = await f(); if (e?.length) await onEntries(e); } catch (err) { onError(err); } };
  drop.addEventListener('dragover', (e) => { e.preventDefault(); onHover(true); });
  drop.addEventListener('dragleave', () => onHover(false));
  drop.addEventListener('drop', (e) => { e.preventDefault(); onHover(false); run(() => fromDrop(e.dataTransfer)); });
  button.addEventListener('click', () => run(() => pickFolder(input)));
}

/** the main file of a set: the single CATProduct/assembly if there is one, else the largest recognised file */
export function pickMain(entries) {
  const prod = entries.filter((e) => /\.catproduct$/i.test(e.path));
  if (prod.length === 1) return prod[0].path;
  return entries.filter((e) => /\.(catpart|catproduct|stp|step|stl|obj|ply|off|glb|gltf|3mf|dxf|3dxml)$/i.test(e.path)).sort((a, b) => b.file.size - a.file.size)[0]?.path;
}
