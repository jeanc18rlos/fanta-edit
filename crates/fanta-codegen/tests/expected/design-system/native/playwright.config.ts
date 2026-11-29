import { defineConfig, devices } from "@playwright/test";

const storybook = "http://localhost:6107";

export default defineConfig({
  testDir: "./tests",
  // The engine's renders in the workspace's goldens/ folder are the expected
  // images; a test run compares against them and never rewrites them.
  snapshotPathTemplate: "{testDir}/../../goldens/{arg}{ext}",
  updateSnapshots: "none",
  fullyParallel: true,
  reporter: [["list"], ["html", { open: "never" }]],
  expect: {
    // Calibrated apart from the web package's, on spec 0017's sample design
    // system (macOS, Chromium 159): react-native-web draws the web's classes
    // but strokes as borders, and the stories differ from the engine's
    // goldens as the web's do. The badge differs in 22 pixels (1.73%) at
    // every per-pixel threshold from 0.02 to 0.1, the worst screen in 96 and
    // the worst bordered story in 57, while changing the primary button's
    // fill class changes 3,025 to 3,115 pixels in six stories. So the budget
    // is the web's: the ratio bounds small stories and the pixel cap large
    // ones.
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
      // The React Native code rendered in Chromium by react-native-web.
      name: "react-native-web",
      use: { ...devices["Desktop Chrome"], deviceScaleFactor: 1, baseURL: storybook },
    },
  ],
  webServer: {
    // Vite allows one preview server per project unless asked; the web
    // package's tests may be serving theirs.
    command: "vite preview --outDir storybook-static --port 6107 --strictPort --bypass-lock",
    url: `${storybook}/iframe.html`,
    reuseExistingServer: false,
  },
});
