import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";

type StoryFrame = { id: string; golden: string };

const stories: StoryFrame[] = JSON.parse(
  readFileSync(new URL("./stories.json", import.meta.url), "utf8"),
);

// Each story is compared with the engine's render of the same design node:
// a failure names the story and writes the difference image to test-results/.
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
