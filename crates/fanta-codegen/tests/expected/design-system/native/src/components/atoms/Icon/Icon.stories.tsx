import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../../lib/golden-frame";
import { Icon } from "./Icon";

const meta = {
  title: "Atoms/Icon",
  component: Icon,
  decorators: [goldenFrame],
} satisfies Meta<typeof Icon>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000E", golden: "atoms-icon--default.png" } },
};

export const DefaultThemeDark: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000E", golden: "atoms-icon--default-theme-dark.png", modes: ["theme--dark"] } },
};
