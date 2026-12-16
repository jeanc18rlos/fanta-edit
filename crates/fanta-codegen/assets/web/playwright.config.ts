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
    // Calibrated on spec 0019's sample design system (macOS, Chromium 159):
    // the engine and the browser rasterize text differently. The worst small
    // story (white text on a 51 by 25 px badge) differs in 22 pixels, 1.73%,
    // at every per-pixel threshold from 0.02 to 0.25, and the worst screen in
    // 96. Below 0.1 the comparison counts shading noise that changes with the
    // platform and browser build. Playwright allows the smaller budget: the
    // ratio bounds small stories, and the pixel cap keeps a screen's (6,583
    // pixels at 2%) under what a missing outlined button changes (433).
    toHaveScreenshot: {
      threshold: 0.1,
      maxDiffPixelRatio: 0.02,
      maxDiffPixels: 200,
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
