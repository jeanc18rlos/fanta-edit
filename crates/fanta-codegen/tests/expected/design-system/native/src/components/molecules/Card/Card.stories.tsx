import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../../lib/golden-frame";
import { Card } from "./Card";

const meta = {
  title: "Molecules/Card",
  component: Card,
  decorators: [goldenFrame],
} satisfies Meta<typeof Card>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000J", golden: "molecules-card--default.png" } },
};

export const DefaultThemeDark: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000J", golden: "molecules-card--default-theme-dark.png", modes: ["theme--dark"] } },
};
