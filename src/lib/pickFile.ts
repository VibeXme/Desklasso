import { invoke } from "@tauri-apps/api/core";

/* WebView2 can't open its file picker while Desklasso runs as administrator, so on Windows the app
   opens the system's own one (src-tauri/src/file_picker.rs). */

/** What sharing a file needs of it; a `File` fits too. */
export interface FileSource {
  name: string;
  size: number;
  slice(start: number, end: number): Blob | Promise<Blob>;
  close?(): void;
}

const READ_BYTES = 4 * 1024 * 1024;
/** Pictures and CSS are read whole. */
const MAX_WHOLE_BYTES = 100 * 1024 * 1024;
const TYPES: Record<string, string> = {
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", jfif: "image/jpeg", webp: "image/webp",
  gif: "image/gif", bmp: "image/bmp", css: "text/css", txt: "text/plain",
};

export const hasNativePicker = () => /Windows/.test(navigator.userAgent) && "__TAURI_INTERNALS__" in window;

export function fileKind(accept: string): "image" | "css" | "any" {
  return accept.includes("image/") ? "image" : accept.includes("css") ? "css" : "any";
}

export async function pickFiles(kind: string, multiple: boolean): Promise<FileSource[]> {
  const picked = await invoke<{ id: number; name: string; size: number }[]>("pick_files", { kind, multiple });
  return picked.map(({ id, name, size }) => ({
    name,
    size,
    slice: async (start, end) => new Blob([await invoke<ArrayBuffer>("read_picked", { id, offset: start, len: end - start })]),
    close: () => void invoke("close_picked", { ids: [id] }).catch(() => {}),
  }));
}

/** A picture small enough to look at before it is sent. */
export async function asPicture(source: FileSource): Promise<Blob | null> {
  const type = TYPES[source.name.split(".").pop()?.toLowerCase() ?? ""];
  if (!type?.startsWith("image/") || source.size > 30 * 1024 * 1024) return null;
  const parts: Blob[] = [];
  for (let at = 0; at < source.size; at += READ_BYTES) parts.push(await source.slice(at, Math.min(source.size, at + READ_BYTES)));
  return new Blob(parts, { type });
}

async function whole(source: FileSource): Promise<File> {
  try {
    if (source.size > MAX_WHOLE_BYTES) throw new Error(`${source.name} is too big.`);
    const parts: Blob[] = [];
    for (let at = 0; at < source.size; at += READ_BYTES) parts.push(await source.slice(at, Math.min(source.size, at + READ_BYTES)));
    const type = TYPES[source.name.split(".").pop()?.toLowerCase() ?? ""] ?? "";
    return new File(parts, source.name, { type });
  } finally {
    source.close?.();
  }
}

/** Every file input on the page opens the Windows picker and then changes as usual. */
export function installWindowsPicker(onError: (message: string) => void): () => void {
  if (!hasNativePicker()) return () => {};
  let open = false;
  const onClick = (event: MouseEvent) => {
    const input = event.target;
    if (!(input instanceof HTMLInputElement) || input.type !== "file") return;
    event.preventDefault();
    if (open) return;
    open = true;
    void (async () => {
      const sources = await pickFiles(fileKind(input.accept), input.multiple);
      if (!sources.length) return;
      const list = new DataTransfer();
      for (const source of sources) list.items.add(await whole(source));
      input.files = list.files;
      input.dispatchEvent(new Event("change", { bubbles: true }));
    })()
      .catch((error) => onError(error instanceof Error ? error.message : String(error)))
      .finally(() => { open = false; });
  };
  document.addEventListener("click", onClick);
  return () => document.removeEventListener("click", onClick);
}
