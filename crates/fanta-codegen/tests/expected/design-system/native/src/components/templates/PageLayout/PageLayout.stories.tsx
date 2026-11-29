import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../../lib/golden-frame";
import { PageLayout } from "./PageLayout";

const meta = {
  title: "Templates/PageLayout",
  component: PageLayout,
  decorators: [goldenFrame],
} satisfies Meta<typeof PageLayout>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000V", golden: "templates-pagelayout--default.png" } },
};

export const DefaultThemeDark: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000V", golden: "templates-pagelayout--default-theme-dark.png", modes: ["theme--dark"] } },
};
