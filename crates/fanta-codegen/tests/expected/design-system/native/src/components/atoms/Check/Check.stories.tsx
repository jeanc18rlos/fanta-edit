import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../../lib/golden-frame";
import { Check } from "./Check";

const meta = {
  title: "Atoms/Check",
  component: Check,
  decorators: [goldenFrame],
} satisfies Meta<typeof Check>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  parameters: { fanta: { node: "n_0000000000000000000000000G", golden: "atoms-check--default.png" } },
};
