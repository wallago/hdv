import { expect, test } from "vitest";
import { demand } from "./market";

test("demand uses market units per day, independently of lot size", () => {
  expect([null, 0, 0.14, 1, 9.99, 10, 99.99, 100, 1000, 1000.01].map(demand)).toEqual([
    "Unknown",
    "Forbidden",
    "Forbidden",
    "To avoid",
    "To avoid",
    "Bof",
    "Bof",
    "Fast",
    "Fast",
    "Very fast",
  ]);
});
