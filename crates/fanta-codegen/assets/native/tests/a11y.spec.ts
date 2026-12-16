import { readFileSync } from "node:fs";
import { join } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

type StoryFrame = { id: string };

const stories: StoryFrame[] = JSON.parse(readFileSync(join(__dirname, "stories.json"), "utf8"));

// axe reads the DOM react-native-web makes of the React Native code.
test.describe("React Native in a browser (react-native-web)", () => {
  for (const story of stories) {
    test(story.id, async ({ page }) => {
      await page.goto(`/iframe.html?id=${story.id}&viewMode=story`);
      await page.locator(`[data-fanta-frame="${story.id}"]`).waitFor();
      const results = await new AxeBuilder({ page }).include("#storybook-root").analyze();
      const blocking = results.violations
        .filter((violation) => violation.impact === "serious" || violation.impact === "critical")
        .map((violation) => `${violation.id} (${violation.impact}): ${violation.help}`);
      expect(blocking, "serious and critical axe violations").toEqual([]);
    });
  }
});
