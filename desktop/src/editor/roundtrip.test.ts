import { SourceText, minimalChange, setSource } from "./source";
import { test, expect } from "vitest";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { structuredDecorations, decorationField } from "./decorations";
import { present } from "./presentation";
import { fixture, oracle } from "../../tests/fixture";
import type { Analysis } from "../api";
test("CodeMirror decorations never change saved bytes, commands preserve CRLF exactly", () => {
  const original = fixture.document.markdown.replaceAll("\n", "\r\n");
  const analysis = oracle("analyze_skill", { markdown: original }) as Analysis;
  const mapping = new SourceText(original);
  const view = new EditorView({
    state: EditorState.create({
      doc: mapping.normalized,
      extensions: [EditorState.lineSeparator.of("\n"), structuredDecorations],
    }),
    parent: document.body,
  });
  view.dispatch({
    effects: present.of({
      analysis,
      source: original,
      frontmatter: fixture.info.frontmatter,
      raw: false,
      onblock: () => {},
    }),
  });
  expect(
    view.state.sliceDoc(0, view.state.doc.length).replaceAll("\n", "\r\n"),
  ).toBe(original);
  expect(view.dom.querySelectorAll(".only-header")).toHaveLength(
    analysis.blocks.length,
  );
  const decorated = new Set<number>();
  const bands = view.state.field(decorationField);
  bands.between(0, view.state.doc.length, (from, _to, decoration) => {
    if (decoration.spec.class?.startsWith("only-band")) decorated.add(from);
  });
  // The band runs over the lines inside each block; its marker lines take no space of their own.
  for (const block of analysis.blocks) {
    const first = view.state.doc.lineAt(
      mapping.toEditor(block.opening.from),
    ).number;
    const last = view.state.doc.lineAt(
      mapping.toEditor(block.closing.to),
    ).number;
    expect(decorated.has(view.state.doc.line(first).from)).toBe(false);
    expect(decorated.has(view.state.doc.line(last).from)).toBe(false);
    for (let number = first + 1; number < last; number++)
      expect(decorated.has(view.state.doc.line(number).from)).toBe(true);
  }
  expect(view.dom.querySelector(".value-pill")).toHaveTextContent(
    "Recordings archive",
  );
  const from = original.indexOf("Transcribe");
  const to = from + "Transcribe the audio.".length;
  const result = oracle("edit_skill_draft", {
    markdown: original,
    metadata: fixture.document.metadata,
    edit: {
      kind: "only",
      from,
      to,
      selectors: { harness: ["codex"] },
      existing: false,
    },
  }) as { markdown: string; metadata: string };
  view.dispatch({
    changes: {
      from: 0,
      to: view.state.doc.length,
      insert: new SourceText(result.markdown).normalized,
    },
    effects: setSource.of(result.markdown),
  });
  expect(
    view.state.sliceDoc(0, view.state.doc.length).replaceAll("\n", "\r\n"),
  ).toBe(
    original.slice(0, from) +
      "<!-- only harness=codex -->\r\n" +
      original.slice(from, to) +
      "\r\n<!-- /only -->" +
      original.slice(to),
  );
  expect(result.metadata).toBe(fixture.document.metadata);
  view.dispatch({
    effects: present.of({
      analysis,
      frontmatter: null,
      raw: true,
      onblock: () => {},
    }),
  });
  expect(
    view.state.sliceDoc(0, view.state.doc.length).replaceAll("\n", "\r\n"),
  ).toBe(result.markdown);
  view.destroy();
});
test("core edits conditions, variables and description without touching unrelated source", () => {
  const md = fixture.document.markdown;
  const block = fixture.analysis.blocks[0];
  const edited = oracle("edit_skill_draft", {
    markdown: md,
    metadata: fixture.document.metadata,
    edit: {
      kind: "only",
      from: block.opening.from,
      to: block.opening.to,
      selectors: { harness: ["claude"] },
      existing: true,
    },
  }) as { markdown: string };
  expect(edited.markdown).toBe(
    md.replace("<!-- only harness=codex -->", "<!-- only harness=claude -->"),
  );
  const variable = fixture.analysis.variables[0];
  const value = oracle("edit_skill_draft", {
    markdown: md,
    edit: {
      kind: "variable",
      ...variable.range,
      name: "paths.recordings_archive",
    },
  }) as { markdown: string };
  expect(value.markdown).toBe(md);
  const description = oracle("edit_skill_draft", {
    markdown: md,
    edit: { kind: "description", value: "A new description" },
  }) as { markdown: string };
  expect(description.markdown).toBe(
    md.replace(
      "description: Process meeting recordings into a searchable archive.",
      'description: "A new description"',
    ),
  );
});

test("mixed line endings and Unicode preserve source/editor range boundaries", () => {
  const original = "🐿 first\r\nsecond\nthird\r\nlast";
  const map = new SourceText(original);
  expect(map.normalized).toBe("🐿 first\nsecond\nthird\nlast");
  for (let p = 0; p <= map.normalized.length; p++)
    expect(map.toEditor(map.toSource(p))).toBe(p);
  const from = map.toSource(map.normalized.indexOf("second"));
  const to = map.toSource(map.normalized.indexOf("second") + 6);
  expect(original.slice(0, from) + "edited" + original.slice(to)).toBe(
    "🐿 first\r\nedited\nthird\r\nlast",
  );
});

test("minimal changes rewrite only what differs and reproduce the target exactly", () => {
  for (const [current, next, expected] of [
    ["same", "same", { from: 4, to: 4, insert: "" }],
    ["keep one keep", "keep two keep", { from: 5, to: 8, insert: "two" }],
    ["aaa", "aaaa", { from: 3, to: 3, insert: "a" }],
    ["aaaa", "aaa", { from: 3, to: 4, insert: "" }],
    ["", "new", { from: 0, to: 0, insert: "new" }],
    ["old", "", { from: 0, to: 3, insert: "" }],
  ] as const) {
    const change = minimalChange(current, next);
    expect(change).toEqual(expected);
    expect(
      current.slice(0, change.from) + change.insert + current.slice(change.to),
    ).toBe(next);
  }
});
