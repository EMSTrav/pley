import { describe, expect, it } from "vitest";
import { catchUpRate, roomPosition } from "./roomSync";

describe("roomPosition", () => {
  it("moves on while the room runs, and stands still while it doesn't", () => {
    expect(roomPosition({ positionMs: 60_000, running: true, at: 1_000 }, 3_500)).toBe(62_500);
    expect(roomPosition({ positionMs: 60_000, running: false, at: 1_000 }, 3_500)).toBe(60_000);
  });
});

describe("catchUpRate", () => {
  it("plays faster behind the room and slower ahead of it, by 5 % at most", () => {
    expect(catchUpRate(120, 1)).toBeCloseTo(1.03);
    expect(catchUpRate(-120, 1)).toBeCloseTo(0.97);
    expect(catchUpRate(2_500, 1)).toBe(1.05);
    expect(catchUpRate(-2_500, 1)).toBe(0.95);
  });

  it("starts only when it is worth it, and then goes on until it is even", () => {
    expect(catchUpRate(60, 1)).toBe(1);
    expect(catchUpRate(60, 1.03)).toBeGreaterThan(1);
    expect(catchUpRate(20, 1.03)).toBe(1);
  });
});
