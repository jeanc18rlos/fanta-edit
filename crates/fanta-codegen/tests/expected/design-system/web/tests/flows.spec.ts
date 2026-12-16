import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";

type Screen = {
  name: string;
  design: string;
  route: string;
  links: { node: string; to: string }[];
};

const manifest: { screens: Screen[] } = JSON.parse(
  readFileSync(new URL("../../fanta-codegen.json", import.meta.url), "utf8"),
);

// One test per prototype reaction that navigates on click, read from the
// manifest, so the tests follow the design on every generation.
for (const screen of manifest.screens) {
  for (const link of screen.links) {
    const target = manifest.screens.find((candidate) => candidate.route === link.to);
    test(`${screen.name}: ${link.node} opens ${target?.name ?? link.to}`, async ({ page }) => {
      expect(target, `a screen at ${link.to}`).toBeDefined();
      await page.goto(`/#${screen.route}`);
      await page.locator(`[data-fanta-id="${screen.design}"]`).waitFor();
      await page.locator(`[data-fanta-id="${link.node}"]`).first().click();
      await expect(page.locator(`[data-fanta-id="${target?.design}"]`)).toBeVisible();
    });
  }
}
