import { EditorState, StateField, type Text } from "@codemirror/state";
import { SearchQuery, setSearchQuery } from "@codemirror/search";
import { present } from "./presentation";
import { setSource } from "./source";

// A description edit, undo or switch from source mode can precede the next
// Rust analysis. Locate the closing delimiter in the current LF-normalized
// document so a stale offset can neither expose YAML nor hide body text.
function afterHeader(doc: Text): number {
  if (doc.line(1).text !== "---") return 0;
  for (let number = 3; number < doc.lines; number++) {
    const line = doc.line(number);
    if (line.text === "---") return line.to + 1;
  }
  return 0;
}

export const bodyStart = StateField.define<number>({
  create: () => 0,
  update(start, tr) {
    for (const effect of tr.effects)
      if (effect.is(present))
        return !effect.value.raw && effect.value.frontmatter
          ? afterHeader(tr.newDoc)
          : 0;
    return start && tr.changes.touchesRange(0, start - 1)
      ? afterHeader(tr.newDoc)
      : start;
  },
});

// Atomic ranges control cursor movement, but Backspace can delete an entire
// atomic range. Reject edits across the boundary as a unit (including moves).
// Structured commands and external reloads carry an exact source snapshot.
const protectHeader = EditorState.transactionFilter.of((tr) => {
  const start = tr.startState.field(bodyStart);
  if (!start || !tr.docChanged || tr.effects.some((e) => e.is(setSource)))
    return tr;
  return tr.changes.touchesRange(0, start - 1) ? {} : tr;
});

function inBody(_match: string, state: EditorState, from: number) {
  return from >= state.field(bodyStart);
}

// Include queries CodeMirror creates itself, e.g. Find over selected text.
// The predicate reads the current mode even if the panel stays open.
const searchBody = EditorState.transactionExtender.of((tr) => {
  for (const effect of tr.effects)
    if (effect.is(setSearchQuery) && !effect.value.test)
      return {
        effects: setSearchQuery.of(
          new SearchQuery({ ...effect.value, test: inBody }),
        ),
      };
  return null;
});

export const frontmatterProtection = [bodyStart, protectHeader, searchBody];
