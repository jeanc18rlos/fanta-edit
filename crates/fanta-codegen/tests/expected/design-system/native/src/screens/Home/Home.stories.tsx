import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../lib/golden-frame";
import { Home } from "./Home";

const meta = {
  title: "Screens/Home",
  component: Home,
  decorators: [goldenFrame],
} satisfies Meta<typeof Home>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  parameters: { fanta: { node: "n_00000000000000000000000003", golden: "screens-home--default.png" } },
};

export const DefaultThemeDark: Story = {
  parameters: { fanta: { node: "n_00000000000000000000000003", golden: "screens-home--default-theme-dark.png", modes: ["theme--dark"] } },
};
