import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../lib/golden-frame";
import { About } from "./About";

const meta = {
  title: "Screens/About",
  component: About,
  decorators: [goldenFrame],
} satisfies Meta<typeof About>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {
  parameters: { fanta: { node: "n_00000000000000000000000004", golden: "screens-about--default.png" } },
};
