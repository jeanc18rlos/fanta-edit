import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../../lib/golden-frame";
import { Header } from "./Header";

const meta = {
  title: "Organisms/Header",
  component: Header,
  decorators: [goldenFrame],
} satisfies Meta<typeof Header>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000Q", golden: "organisms-header--default.png" } },
};

export const DefaultThemeDark: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000Q", golden: "organisms-header--default-theme-dark.png", modes: ["theme--dark"] } },
};
