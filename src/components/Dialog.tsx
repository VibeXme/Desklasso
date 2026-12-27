import { useEffect, useRef, type ReactNode } from "react";

/** A window in the middle. Escape and a click beside it close it, and the focus goes back where it was. */
export function Dialog({ label, onClose, children }: { label: string; onClose: () => void; children: ReactNode }) {
  const box = useRef<HTMLDialogElement>(null);
  useEffect(() => { if (!box.current?.open) box.current?.showModal(); }, []);
  return (
    <dialog ref={box} className="vmax-dialog" aria-label={label} data-stream-controls data-native-video-overlay onClose={onClose}
      onKeyDown={(event) => event.stopPropagation()}
      onClick={(event) => { if (event.target === event.currentTarget) event.currentTarget.close(); }}>
      <div>{children}</div>
    </dialog>
  );
}
