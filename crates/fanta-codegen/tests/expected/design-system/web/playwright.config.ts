import { defineConfig, devices } from "@playwright/test";

const storybook = "http://localhost:6106";
const app = "http://localhost:4273";

export default defineConfig({
  testDir: "./tests",
  // The engine's renders in the workspace's goldens/ folder are the expected
  // images; a test run compares against them and never rewrites them.
  snapshotPathTemplate: "{testDir}/../../goldens/{arg}{ext}",
  updateSnapshots: "none",
  fullyParallel: true,
  reporter: [["list"], ["html", { open: "never" }]],
  expect: {
    // Calibrated on spec 0017's sample design system (macOS, Chromium 159):
    // the engine and the browser rasterize text differently, and the worst
    // story (white text on a 51 by 25 px badge) differs in 1.73% of its pixels
    // at every per-pixel threshold from 0.02 to 0.25; every other story stays
    // under 0.4% from 0.1 up. Below 0.1 the comparison counts shading noise
    // that changes with the platform and browser build.
    toHaveScreenshot: {
      threshold: 0.1,
      maxDiffPixelRatio: 0.02,
      animations: "disabled",
      caret: "hide",
    },
  },
  projects: [
    {
      name: "stories",
      testMatch: ["golden.spec.ts", "a11y.spec.ts"],
      use: { ...devices["Desktop Chrome"], deviceScaleFactor: 1, baseURL: storybook },
    },
    {
      name: "flows",
      testMatch: ["flows.spec.ts"],
      use: { ...devices["Desktop Chrome"], deviceScaleFactor: 1, baseURL: app },
    },
  ],
  webServer: [
    {
      // Vite allows one preview server per project unless asked; the app's
      // build is the other one.
      command: "vite preview --outDir storybook-static --port 6106 --strictPort --bypass-lock",
      url: `${storybook}/iframe.html`,
      reuseExistingServer: false,
    },
    {
      command: "vite preview --port 4273 --strictPort",
      url: app,
      reuseExistingServer: false,
    },
  ],
});
