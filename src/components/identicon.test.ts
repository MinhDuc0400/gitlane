import { expect, test } from "vitest";
import { avatarKey, identicon, identiconPath } from "./identicon";

test("the_same_name_always_gives_the_same_picture", () => {
  expect(identicon("Duc Nguyen")).toEqual(identicon("Duc Nguyen"));
});

test("case_and_surrounding_space_do_not_change_the_picture", () => {
  expect(identicon("  duc NGUYEN ")).toEqual(identicon("Duc Nguyen"));
  expect(avatarKey("  ĐỨC ")).toBe("đức");
});

test("composed_and_decomposed_unicode_are_the_same_person", () => {
  // "Đức" typed with precomposed ứ versus u + combining acute accent + the horn.
  expect(identicon("Đức")).toEqual(identicon("Đức".normalize("NFD")));
});

test("the_picture_is_always_mirrored_left_to_right_on_a_5_by_5_grid", () => {
  for (const name of ["a", "b", "Alice", "Bob Smith", "", "🙂", "x".repeat(500)]) {
    const { cells, hue } = identicon(name);
    expect(cells).toHaveLength(5);
    for (const row of cells) {
      expect(row).toHaveLength(5);
      expect(row[0]).toBe(row[4]);
      expect(row[1]).toBe(row[3]);
    }
    expect(Number.isInteger(hue) && hue >= 0 && hue < 360).toBe(true);
  }
});

test("no_name_gives_a_blank_picture", () => {
  for (let i = 0; i < 2000; i++) {
    expect(identicon(`author ${i}`).cells.some((row) => row.some(Boolean))).toBe(true);
  }
});

test("different_names_mostly_give_different_pictures", () => {
  const seen = new Set<string>();
  for (let i = 0; i < 200; i++) {
    const { cells, hue } = identicon(`person ${i}`);
    seen.add(`${identiconPath(cells)}|${hue}`);
  }
  expect(seen.size).toBeGreaterThan(180);
});

test("the_path_has_one_unit_square_per_block", () => {
  const cells = [
    [true, false, false, false, true],
    [false, false, false, false, false],
    [false, false, true, false, false],
    [false, false, false, false, false],
    [false, false, false, false, false],
  ];
  expect(identiconPath(cells)).toBe("M0 0h1v1h-1zM4 0h1v1h-1zM2 2h1v1h-1z");
});
