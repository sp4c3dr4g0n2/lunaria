import { expect, test } from "vitest";
import { gist, local, size, timeline, weeks, when } from "./util";

const m = (id: number, role: string, content: string, x = {}) => ({ id, role, content, images: "[]", tool_calls: "[]", created: 0, ...x });

test("tool calls fold into one block and errors show", () => {
  const calls = (...ids: string[]) => ({ tool_calls: JSON.stringify(ids.map((id) => ({ id, name: "file_read", args: { path: id } }))) });
  const t = timeline([
    m(1, "user", "hi\n\n<untrusted-content source=\"room\">secret</untrusted-content>"),
    m(2, "assistant", "", calls("a", "b")),
    m(3, "tool", "ok", { tool_call_id: "a" }),
    m(4, "tool", "Error: no", { tool_call_id: "b" }),
    m(5, "assistant", "", calls("c")),
    m(6, "user", "<untrusted-content source=\"screenshot\">x</untrusted-content>", { images: '["data:image/png;base64,AA"]' }),
    m(7, "assistant", "done"),
  ]);
  expect(t.map((x) => x.kind)).toEqual(["user", "steps", "assistant"]);
  expect(t[0].text).toBe("hi");
  expect(t[1].steps.map((s) => s.status)).toEqual(["ok", "error", "running"]);
});

test("dates", () => {
  const now = new Date(2026, 11, 31, 12);
  expect(when(+new Date(2027, 0, 1, 10) / 1000, now)).toMatch(/^Tomorrow/);
  expect(when(null)).toBe("");
  expect(local(new Date(2026, 0, 5, 9, 7))).toBe("2026-01-05T09:07");
  const w = weeks(new Date(2026, 1, 1));
  expect([w.length, w[0][0].getDate(), w[0][6].getDate()]).toEqual([5, 26, 1]);
});

test("small formats", () => {
  expect([size(0), size(999), size(1500), size(2.5e9)]).toEqual(["0 B", "999 B", "1.5 KB", "2.5 GB"]);
  expect(gist({ id: 3, path: "a/b" })).toBe("a/b");
  expect(gist(null)).toBe("");
});
