// @vitest-environment happy-dom
import { expect, test } from "vitest";
import { series, typed } from "./Dashboards";

test("typed figures", () => {
  expect(typed("Month, Sales; Costs\nJan, 10, 4.5\nFeb, -2, 0")).toEqual([{ label: "Jan", Sales: 10, Costs: 4.5 }, { label: "Feb", Sales: -2, Costs: 0 }]);
  for (const bad of ["", "Month, Sales", "Month\nJan", "Month, Sales\nJan, ten", "Month, Sales\nJan"]) expect(() => typed(bad)).toThrow();
});

test("series keep their order when a later row adds one", () => {
  expect(series([{ label: "a", Revenue: 1 }, { label: "b", Costs: 2, Revenue: 3, note: "x" }])).toEqual(["Revenue", "Costs"]);
});
