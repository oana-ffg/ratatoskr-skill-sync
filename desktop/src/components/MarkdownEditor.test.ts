import { render, waitFor } from "@testing-library/svelte";
import { test, expect, vi } from "vitest";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import {
  copyLineDown,
  selectAll,
  deleteCharBackward,
  copyLineUp,
  moveLineDown,
  moveLineUp,
  splitLine,
  transposeChars,
  undo,
} from "@codemirror/commands";
import {
  SearchQuery,
  findNext,
  findPrevious,
  openSearchPanel,
  setSearchQuery,
  replaceAll,
} from "@codemirror/search";
import MarkdownEditor from "./MarkdownEditor.svelte";
import { fixture, oracle } from "../../tests/fixture";
import { sourceField } from "../editor/source";
import type { Analysis, EditorView as Info } from "../api";
test("the actual editor preserves mixed line endings through typing, structured commands and undo", () => {
  const original = fixture.document.markdown
    .replace("## Steps\n", "## Steps\r\n")
    .replace("🐿", "🐿");
  const info = oracle("editor_view", { markdown: original }) as Info;
  const analysis = oracle("analyze_skill", { markdown: original }) as Analysis;
  const changed = vi.fn();
  const { container, component } = render(MarkdownEditor, {
    label: "Skill Markdown editor",
    value: original,
    analysis,
    frontmatter: info.frontmatter,
    onchange: changed,
    onselection: vi.fn(),
    onblock: vi.fn(),
  });
  const view = EditorView.findFromDOM(
    container.querySelector(".cm-editor") as HTMLElement,
  )!;
  const position = view.state.doc.toString().indexOf("Transcribe");
  view.dispatch({
    changes: {
      from: position,
      to: position + 10,
      insert: "Transcribe carefully",
    },
  });
  expect(changed).toHaveBeenLastCalledWith(
    original.replace("Transcribe", "Transcribe carefully"),
  );
  undo(view);
  expect(view.state.field(sourceField).source).toBe(original);
  const command = oracle("edit_skill_draft", {
    markdown: original,
    edit: { kind: "description", value: "Changed description" },
  }) as { markdown: string };
  component.replace(command.markdown);
  expect(changed).toHaveBeenLastCalledWith(command.markdown);
  undo(view);
  expect(view.state.field(sourceField).source).toBe(original);
});

test("realistic multi-paragraph skill hides whole frontmatter blocks and enables line numbers only in source mode", async () => {
  const document = oracle("realistic_document") as { markdown: string };
  const info = oracle("editor_view", {
    markdown: document.markdown,
    metadata: "",
  }) as Info;
  const analysis = oracle("analyze_skill", {
    markdown: document.markdown,
  }) as Analysis;
  const changed = vi.fn();
  const { container, rerender } = render(MarkdownEditor, {
    label: "Skill Markdown editor",
    value: document.markdown,
    analysis,
    frontmatter: info.frontmatter,
    onchange: changed,
    onselection: vi.fn(),
    onblock: vi.fn(),
    raw: false,
  });
  await waitFor(() =>
    expect(container.querySelector(".cm-content")).toHaveTextContent(
      "Inspect the application",
    ),
  );
  expect(container.querySelector(".cm-gutters")).toBeNull();
  expect(container.querySelector(".cm-content")).not.toHaveTextContent(
    "description:",
  );
  const view = EditorView.findFromDOM(
    container.querySelector(".cm-editor") as HTMLElement,
  )!;
  const { decorationField } = await import("../editor/decorations");
  let replacement: { from: number; to: number; block: boolean } | undefined;
  view.state
    .field(decorationField)
    .between(0, view.state.doc.length, (from, to, decoration) => {
      if (from === 0) replacement = { from, to, block: decoration.spec.block };
    });
  expect(replacement).toEqual({
    from: 0,
    to: info.frontmatter.to,
    block: true,
  });
  await rerender({ raw: true });
  await waitFor(() =>
    expect(container.querySelector(".cm-lineNumbers")).not.toBeNull(),
  );
  expect(container.querySelector(".cm-content")).toHaveTextContent(
    "description:",
  );
  await rerender({ raw: false });
  await waitFor(() =>
    expect(container.querySelector(".cm-gutters")).toBeNull(),
  );
  expect(view.state.field(sourceField).source).toBe(document.markdown);
  expect(changed).not.toHaveBeenCalled();
});

function typeBurst(view: EditorView, position: number, text: string) {
  for (const [index, char] of [...text].entries())
    view.dispatch({
      changes: { from: position + index, insert: char },
      selection: { anchor: position + index + 1 },
      userEvent: "input.type",
    });
}

function mountSource(
  value: string,
  analysis: Analysis = { blocks: [], variables: [], diagnostics: [] },
  frontmatter: Info["frontmatter"] | null = null,
) {
  const changed = vi.fn();
  const rendered = render(MarkdownEditor, {
    label: "Editor",
    value,
    analysis,
    frontmatter,
    onchange: changed,
    onselection: vi.fn(),
    onblock: vi.fn(),
  });
  const view = EditorView.findFromDOM(
    rendered.container.querySelector(".cm-editor") as HTMLElement,
  )!;
  return { ...rendered, view, changed };
}

function mountSkill(newline = "\n") {
  const header = "---\nname: example\ndescription: Example\n---\n".replaceAll(
    "\n",
    newline,
  );
  const body = "# Example\nSecond line".replaceAll("\n", newline);
  const value = header + body;
  const info = oracle("editor_view", { markdown: value, metadata: "" }) as Info;
  const editor = mountSource(value, undefined, info.frontmatter);
  return {
    ...editor,
    header,
    body,
    start: header.replaceAll("\r\n", "\n").length,
  };
}

test.each(["\n", "\r\n"])(
  "Backspace stops at the first visible character (%j)",
  (newline) => {
    const { view, changed, header, body, start } = mountSkill(newline);
    const backspace = () =>
      runScopeHandlers(
        view,
        new KeyboardEvent("keydown", { key: "Backspace", keyCode: 8 }),
        "editor",
      );
    expect(backspace()).toBe(true);
    moveLineUp(view);
    expect(view.state.selection.main.head).toBe(start);
    expect(changed).not.toHaveBeenCalled();
    typeBurst(view, start, "!");
    expect(changed).toHaveBeenLastCalledWith(header + "!" + body);
    backspace();
    backspace();
    expect(view.state.field(sourceField).source).toBe(header + body);
    expect(changed).toHaveBeenCalledTimes(2);
  },
);

test("Select All replaces just the body, even when the body becomes empty", () => {
  const { view, header, start, body } = mountSkill("\r\n");
  selectAll(view);
  expect(view.state.selection.main.from).toBe(start);
  view.dispatch(view.state.replaceSelection("New body"));
  expect(view.state.field(sourceField).source).toBe(header + "New body");
  undo(view);
  expect(view.state.field(sourceField).source).toBe(header + body);
  view.dispatch({ selection: { anchor: view.state.doc.length, head: 0 } });
  deleteCharBackward(view);
  deleteCharBackward(view);
  expect(view.state.field(sourceField).source).toBe(header);
  expect(view.state.selection.main.head).toBe(start);
});

test("Find and Replace follows the visible scope across mode switches", async () => {
  const { view, header, body, rerender, container } = mountSkill();
  openSearchPanel(view);
  view.dispatch({
    effects: setSearchQuery.of(
      new SearchQuery({
        search: "Example",
        caseSensitive: true,
        replace: "Edited",
      }),
    ),
  });
  const count = () => container.querySelector(".find-count")?.textContent;
  expect(count()).toBe("1 match");
  await rerender({ raw: true });
  expect(count()).toBe("2 matches");
  selectAll(view);
  expect(view.state.selection.main.from).toBe(0);
  await rerender({ raw: false });
  expect(count()).toBe("1 match");
  expect(view.state.selection.main.from).toBe(header.length);
  replaceAll(view);
  expect(view.state.field(sourceField).source).toBe(
    header + body.replace("Example", "Edited"),
  );
});

test("source edits and undo move the boundary before analysis catches up", async () => {
  const { view, header, body, rerender, component } = mountSkill();
  await rerender({ raw: true });
  const at = header.indexOf("Example");
  view.dispatch({
    changes: { from: at, insert: "Longer " },
    selection: { anchor: at },
  });
  const longer = header.replace("Example", "Longer Example");
  expect(view.state.field(sourceField).source).toBe(longer + body);
  await rerender({ raw: false, value: longer + body });
  expect(view.state.selection.main.head).toBe(longer.length);
  deleteCharBackward(view);
  expect(view.state.field(sourceField).source).toBe(longer + body);
  undo(view);
  expect(view.state.field(sourceField).source).toBe(header + body);
  component.replace(longer + body);
  view.dispatch({ selection: { anchor: 0 } });
  expect(view.state.selection.main.head).toBe(longer.length);
  deleteCharBackward(view);
  expect(view.state.field(sourceField).source).toBe(longer + body);
});

test("undoing a burst of typing restores the exact source, line endings included", () => {
  const original = "first\r\nsecond\nthird\r\n";
  const { view, changed } = mountSource(original);
  typeBurst(view, 5, "abc");
  expect(view.state.field(sourceField).source).toBe(
    "firstabc\r\nsecond\nthird\r\n",
  );
  undo(view);
  expect(view.state.doc.toString()).toBe("first\nsecond\nthird\n");
  expect(view.state.field(sourceField).source).toBe(original);
  expect(changed).toHaveBeenLastCalledWith(original);
  view.dispatch({ changes: { from: 0, insert: "!" }, userEvent: "input.type" });
  expect(view.state.field(sourceField).source).toBe(`!${original}`);
});

test("Shift+Mod+Z redoes on every platform", () => {
  const mac = /Mac/.test(navigator.platform);
  const { view } = mountSource("text");
  typeBurst(view, 4, "!");
  undo(view);
  expect(
    runScopeHandlers(
      view,
      new KeyboardEvent("keydown", {
        key: "Z",
        keyCode: 90,
        shiftKey: true,
        ctrlKey: !mac,
        metaKey: mac,
      }),
      "editor",
    ),
  ).toBe(true);
  expect(view.state.doc.toString()).toBe("text!");
});

test("a reload from outside ends the undo history instead of replaying it on the new text", async () => {
  const { view, rerender } = mountSource("Deleted at the end.");
  view.dispatch({
    changes: { from: 18, to: 19 },
    userEvent: "delete.backward",
  });
  await rerender({ value: "A different file." });
  await waitFor(() =>
    expect(view.state.field(sourceField).source).toBe("A different file."),
  );
  undo(view);
  expect(view.state.doc.toString()).toBe("A different file.");
  expect(view.state.field(sourceField).source).toBe("A different file.");
});

const OPEN = "<!-- only harness=codex -->";
const CLOSE = "<!-- /only -->";

/** Mounts `value`, which holds one box, with the box drawn. */
async function mountBox(value: string) {
  const opening = {
    from: value.indexOf(OPEN),
    to: value.indexOf(OPEN) + OPEN.length,
  };
  const closing = {
    from: value.indexOf(CLOSE),
    to: value.indexOf(CLOSE) + CLOSE.length,
  };
  const mounted = mountSource(value, {
    blocks: [
      {
        range: { from: opening.from, to: closing.to },
        opening,
        body: { from: opening.to + 1, to: closing.from - 1 },
        closing,
        selectors: { harness: ["codex"] },
        active: true,
        reachable: true,
      },
    ],
    variables: [],
    diagnostics: [],
  });
  await waitFor(() =>
    expect(mounted.view.dom.querySelector(".only-header")).not.toBeNull(),
  );
  return mounted;
}

test("a command rewritten at a box edge keeps the caret it asked for", async () => {
  const value = `${OPEN}\nInside.\n${CLOSE}\nAfter.\n`;
  const { view } = await mountBox(value);
  const from = value.indexOf(".\n" + CLOSE);
  view.dispatch({
    selection: { anchor: from, head: value.indexOf("After.") + 1 },
  });
  // splitLine leaves the caret before the line break it inserts.
  splitLine(view);
  expect(view.state.selection.main.head).toBe(from);
  expect(view.state.field(sourceField).source).toBe(
    `${OPEN}\nInside\n\n${CLOSE}\nfter.\n`,
  );
});

test("transpose stops at a box edge and still works inside a line", async () => {
  const value = `Before.\n${OPEN}\nFirst.\nLast.\n${CLOSE}\nAfter.\n`;
  const { view } = await mountBox(value);
  const source = () => view.state.field(sourceField).source;
  for (const position of [
    value.indexOf("First."),
    value.indexOf("Last.") + 5,
    value.indexOf("After."),
    value.indexOf("Before.") + 7,
  ]) {
    view.dispatch({ selection: { anchor: position } });
    transposeChars(view);
    expect(source()).toBe(value);
  }
  view.dispatch({ selection: { anchor: value.indexOf("First.") + 1 } });
  transposeChars(view);
  expect(source()).toBe(value.replace("First.", "iFrst."));
});

test("moving lines stops at a box edge and works everywhere else", async () => {
  const value = `Above.\nBefore.\n${OPEN}\nFirst.\nLast.\n${CLOSE}\nAfter.\nBelow.\n`;
  const refused = [
    [moveLineDown, "Last."],
    [moveLineUp, "First."],
    [moveLineDown, "Before."],
    [moveLineUp, "After."],
  ] as const;
  for (const [move, line] of refused) {
    const { view, unmount } = await mountBox(value);
    view.dispatch({ selection: { anchor: value.indexOf(line) } });
    move(view);
    expect(view.state.field(sourceField).source).toBe(value);
    unmount();
  }
  // Selections holding a marker stop too: moving the opening one past the only line would empty it.
  const only = `Before.\n${OPEN}\nOnly.\n${CLOSE}\nAfter.\n`;
  const { view, unmount } = await mountBox(only);
  view.dispatch({ selection: { anchor: 0, head: only.indexOf("Only.") } });
  moveLineDown(view);
  expect(view.state.field(sourceField).source).toBe(only);
  unmount();
  const allowed = [
    [moveLineDown, "First.", value.replace("First.\nLast.", "Last.\nFirst.")],
    [moveLineUp, "Last.", value.replace("First.\nLast.", "Last.\nFirst.")],
    [
      moveLineDown,
      "Above.",
      value.replace("Above.\nBefore.", "Before.\nAbove."),
    ],
    [moveLineUp, "Below.", value.replace("After.\nBelow.", "Below.\nAfter.")],
  ] as const;
  for (const [move, line, expected] of allowed) {
    const { view, unmount } = await mountBox(value);
    view.dispatch({ selection: { anchor: value.indexOf(line) } });
    move(view);
    expect(view.state.field(sourceField).source).toBe(expected);
    unmount();
  }
});

test("copying lines refuses one marker of a box without the other", async () => {
  const value = `Before.\n${OPEN}\nFirst.\n${CLOSE}\nAfter.\n`;
  const allowed = [
    [
      "First.",
      copyLineDown,
      `Before.\n${OPEN}\nFirst.\nFirst.\n${CLOSE}\nAfter.\n`,
    ],
    [
      "Before.",
      copyLineDown,
      `Before.\nBefore.\n${OPEN}\nFirst.\n${CLOSE}\nAfter.\n`,
    ],
    [
      "After.",
      copyLineUp,
      `Before.\n${OPEN}\nFirst.\n${CLOSE}\nAfter.\nAfter.\n`,
    ],
  ] as const;
  for (const [line, copy, expected] of allowed) {
    const { view, unmount } = await mountBox(value);
    view.dispatch({ selection: { anchor: value.indexOf(line) } });
    copy(view);
    expect(view.state.field(sourceField).source).toBe(expected);
    unmount();
  }
  for (const copy of [copyLineDown, copyLineUp]) {
    const { view, unmount } = await mountBox(value);
    view.dispatch({
      selection: { anchor: 0, head: value.indexOf("First.") + 2 },
    });
    copy(view);
    expect(view.state.field(sourceField).source).toBe(value);
    unmount();
  }
  // The whole box may be copied.
  const { view, unmount } = await mountBox(value);
  view.dispatch({
    selection: { anchor: 0, head: value.indexOf("After.") + 2 },
  });
  copyLineDown(view);
  expect(view.state.field(sourceField).source).toBe(
    `Before.\n${OPEN}\nFirst.\n${CLOSE}\nAfter.\n`.repeat(2),
  );
  unmount();
});

function findIn(markdown: string) {
  const { container } = render(MarkdownEditor, {
    label: "Skill Markdown editor",
    value: markdown,
    analysis: oracle("analyze_skill", { markdown }) as Analysis,
    frontmatter: null,
    onchange: vi.fn(),
    onselection: vi.fn(),
    onblock: vi.fn(),
  });
  const view = EditorView.findFromDOM(
    container.querySelector(".cm-editor") as HTMLElement,
  )!;
  openSearchPanel(view);
  return {
    view,
    search: (spec: ConstructorParameters<typeof SearchQuery>[0]) =>
      view.dispatch({ effects: setSearchQuery.of(new SearchQuery(spec)) }),
    count: () => container.querySelector(".find-count")?.textContent,
  };
}

test("the find count follows every text match the search selects, overlapping ones included", () => {
  const { view, search, count } = findIn("aaa\n");
  search({ search: "aa" });
  expect(count()).toBe("2 matches");
  findNext(view);
  expect(count()).toBe("1 of 2");
  findPrevious(view);
  expect(view.state.selection.main).toMatchObject({ from: 1, to: 3 });
  expect(count()).toBe("2 of 2");
});

test("regexp counts keep the matches' context and survive empty matches at the end", () => {
  const { view, search, count } = findIn("word\n");
  search({ search: "\\b[^ ]+", regexp: true });
  expect(count()).toBe("1 match");
  search({ search: "[^ ]+", regexp: true, wholeWord: true });
  expect(count()).toBe("1 match");
  findNext(view);
  findNext(view);
  expect(count()).toBe("1 of 1");
  search({ search: "$", regexp: true });
  expect(count()).toBe("2 matches");
});
