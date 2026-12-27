/**
 * Where the arrow keys go inside a menu or a group of radio buttons. Pure: runs under `node --test`.
 */

/** Up and Left go back, Down and Right go on, both wrap; Home and End jump. Null for any other key. */
export function nextIndex(key: string, current: number, count: number): number | null {
  if (count === 0) return null;
  switch (key) {
    case "ArrowDown":
    case "ArrowRight":
      return current < 0 ? 0 : (current + 1) % count;
    case "ArrowUp":
    case "ArrowLeft":
      return current < 0 ? count - 1 : (current - 1 + count) % count;
    case "Home":
      return 0;
    case "End":
      return count - 1;
    default:
      return null;
  }
}

/** Typing a letter goes to the next item that starts with it, after the current one. */
export function indexByLetter(letter: string, labels: readonly string[], current: number): number | null {
  if (letter.length !== 1 || !/\S/.test(letter)) return null;
  const want = letter.toLowerCase();
  for (let step = 1; step <= labels.length; step++) {
    const index = (Math.max(current, -1) + step) % labels.length;
    if (labels[index].trim().toLowerCase().startsWith(want)) return index;
  }
  return null;
}
