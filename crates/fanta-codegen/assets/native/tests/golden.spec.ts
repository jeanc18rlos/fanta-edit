import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";

type StoryFrame = { id: string; golden: string };

const stories: StoryFrame[] = JSON.parse(readFileSync(join(__dirname, "stories.json"), "utf8"));

// Each story is compared with the engine's render of the same design node: a
// failure names the story and writes the difference image to test-results/.
// This is a browser rendering of the React Native code, not a device's.
test.describe("React Native in a browser (react-native-web)", () => {
  for (const story of stories) {
    test(story.id, async ({ page }) => {
      await page.goto(`/iframe.html?id=${story.id}&viewMode=story`);
      const frame = page.locator(`[data-fanta-frame="${story.id}"]`);
      await frame.waitFor();
      await page.evaluate(async () => {
        await document.fonts.ready;
      });
      await expect(frame).toHaveScreenshot(story.golden, { omitBackground: true });
    });
  }
});
