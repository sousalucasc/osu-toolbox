# Missing beatmaps inside collections

Roadmap item 2. Collections can hold beatmaps that aren't in the osu! folder. Today they're only a count ("12 missing") and a per-collection "Remove missing beatmaps" in the right-click menu, which removes all of them.

## What changes

### 1. Unknown beatmap cards in the beatmap list

- When one or more collections are chosen, their missing beatmaps show in the middle list as cards after the installed ones, one per hash, never mixed into the sorted installed beatmaps.
- The card has the same height and layout as a normal row: a plain placeholder where the art goes (an icon such as `file-question`, muted), the title "Unknown beatmap", and the hash as the second line in a monospace or tabular font, muted.
- "All beatmaps" (nothing chosen) shows no unknown cards: there are only installed beatmaps there.
- The search box filters them by hash (a typed hash prefix finds them); any other search hides them.
- They can be selected (click, Shift and Ctrl like other rows), but not dragged and not opened in the Trainer (Enter does nothing on them).
- Right-click menu on one or more unknown cards: "Copy hash" (one hash per line when several) and "Remove from this collection" / "Remove from these collections" (the chosen ones), through the same undoable edit the app already uses.
- Selecting one shows the details panel: title "Unknown beatmap", a line "Not in your osu! folder", the hash with a copy button, and the list of collections it's in (the same "In collections" block normal beatmaps have). Several selected: "N unknown beatmaps" and the same two actions as buttons.

### 2. Remove the ones not on any server, from every collection

- In the Downloads tab, "Missing from collections" panel: after a search finishes, if some missing beatmaps are in no server's index, a button "Remove N not on any server" appears next to the existing action.
- It asks first with the app's confirm dialog: the title "Remove N beatmaps from every collection?" over "They are not on any server. You can undo this." ("It is" for one beatmap). Confirm removes those hashes from every collection in one undoable edit.
- The per-collection "Remove missing beatmaps" in the collection menu stays as it is.

### 3. When osu! is open

- osu! writes `collection.db` and `osu!.db` only when it closes, so beatmaps added in osu! show up after it closes. The empty or hint text that already explains osu! being open stays; no new message.

## Out of scope

- Looking up an unknown beatmap's name online.
- Downloading from the card (the Downloads tab does that).

## Performance

- Missing hashes per collection are already counted at load (`Library::missing`). Building the unknown rows must not rescan all beatmaps per frame: compute the list once when the chosen collections change, the same way installed rows are.
- Measure the time to choose a collection with 5,000 entries before and after; it must stay within 1 ms of today.
