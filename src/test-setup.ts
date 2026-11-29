import "@testing-library/jest-dom/vitest";
import { afterEach, beforeEach } from "vitest";
import { setPlatformForTest } from "./keys/platform";

// Shortcut tests assume the Mac key set whatever machine runs them; a test that needs the other
// platform calls `setPlatformForTest("other")` itself.
beforeEach(() => setPlatformForTest("mac"));
afterEach(() => setPlatformForTest(null));
