import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../../lib/golden-frame";
import { Badge } from "./Badge";

const meta = {
  title: "Atoms/Badge",
  component: Badge,
  decorators: [goldenFrame],
} satisfies Meta<typeof Badge>;

export default meta;
type Story = StoryObj<typeof meta>;

export const KindInfo: Story = {
  args: { kind: "Info" },
  parameters: { fanta: { node: "n_00000000000000000000000010", golden: "atoms-badge--kind-info.png" } },
};

export const KindWarning: Story = {
  args: { kind: "Warning" },
  parameters: { fanta: { node: "n_00000000000000000000000012", golden: "atoms-badge--kind-warning.png" } },
};
