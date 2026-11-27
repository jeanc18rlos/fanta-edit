import { readFileSync } from "node:fs";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

type StoryFrame = { id: string };

const stories: StoryFrame[] = JSON.parse(
  readFileSync(new URL("./stories.json", import.meta.url), "utf8"),
);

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
