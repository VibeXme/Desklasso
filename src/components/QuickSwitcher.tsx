import { useEffect, useRef, useState } from "react";
import { findPlaces, type Place } from "../lib/switcher";
import { Dialog } from "./Dialog";

/** Ctrl+K: goes to a page, a person or an action by typing a part of its name. */
export function QuickSwitcher({ places, onClose }: { places: readonly Place[]; onClose: () => void }) {
  const [text, setText] = useState("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLUListElement>(null);
  const found = findPlaces(places, text);
  const chosen = Math.min(at, found.length - 1);
  useEffect(() => { list.current?.children[chosen]?.scrollIntoView({ block: "nearest" }); }, [chosen]);
  const go = (place: Place | undefined) => {
    if (!place) return;
    onClose();
    place.run();
  };
  return (
    <Dialog label="Quick switcher" onClose={onClose}>
      <input autoFocus role="combobox" aria-expanded="true" aria-controls="vmax-switcher-list" aria-activedescendant={found[chosen] ? `vmax-place-${found[chosen].id}` : undefined}
        aria-label="Go to" placeholder="Go to a page, a person or an action" value={text} spellCheck={false}
        onChange={(event) => { setText(event.target.value); setAt(0); }}
        onKeyDown={(event) => {
          if (event.key === "Enter") { event.preventDefault(); go(found[chosen]); }
          if (event.key !== "ArrowDown" && event.key !== "ArrowUp" || !found.length) return;
          event.preventDefault();
          setAt((chosen + (event.key === "ArrowDown" ? 1 : -1) + found.length) % found.length);
        }} />
      <ul ref={list} id="vmax-switcher-list" role="listbox" aria-label="Results" className="vmax-places">
        {found.map((place, index) => (
          <li key={place.id} id={`vmax-place-${place.id}`} role="option" aria-selected={index === chosen} onPointerMove={() => setAt(index)} onClick={() => go(place)}>
            <span>{place.label}</span><small>{place.kind}</small>
          </li>
        ))}
      </ul>
      {found.length === 0 && <p className="vmax-status">Nothing is called that.</p>}
    </Dialog>
  );
}
