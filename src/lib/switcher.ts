/* What Ctrl+K finds. */

export interface Place {
  id: string;
  label: string;
  /** What kind of thing it is, shown on the right and searched too. */
  kind: string;
  run: () => void;
}

/** Every typed word has to be somewhere; names that start with the text come first. */
export function findPlaces(places: readonly Place[], text: string): Place[] {
  const wanted = text.trim().toLowerCase();
  const words = wanted.split(/\s+/);
  const rank = (place: Place) => {
    const label = place.label.toLowerCase();
    return label.startsWith(wanted) ? 0 : label.split(/\s+/).some((word) => word.startsWith(wanted)) ? 1 : 2;
  };
  return places
    .filter((place) => { const all = `${place.label} ${place.kind}`.toLowerCase(); return words.every((word) => all.includes(word)); })
    .sort((one, other) => rank(one) - rank(other));
}
