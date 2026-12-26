import { useState } from "react";

/** State that is still there the next time Desklasso opens. */
export function useSaved<T>(key: string, first: T) {
  const [value, setValue] = useState<T>(() => {
    try { return JSON.parse(localStorage.getItem(key) ?? "null") ?? first; } catch { return first; }
  });
  return [value, (next: T) => {
    setValue(next);
    try { localStorage.setItem(key, JSON.stringify(next)); } catch { /* It still works until Desklasso closes. */ }
  }] as const;
}
