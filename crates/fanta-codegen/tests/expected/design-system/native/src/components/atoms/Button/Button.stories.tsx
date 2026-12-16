import type { Meta, StoryObj } from "@storybook/react-native-web-vite";
import { goldenFrame } from "../../../lib/golden-frame";
import { Button } from "./Button";

const meta = {
  title: "Atoms/Button",
  component: Button,
  decorators: [goldenFrame],
} satisfies Meta<typeof Button>;

export default meta;
type Story = StoryObj<typeof meta>;

export const SizeSmallStateDefault: Story = {
  args: { size: "Small", state: "Default" },
  parameters: { fanta: { node: "n_00000000000000000000000006", golden: "atoms-button--size-small-state-default.png" } },
};

export const SizeSmallStateDefaultThemeDark: Story = {
  args: { size: "Small", state: "Default" },
  parameters: { fanta: { node: "n_00000000000000000000000006", golden: "atoms-button--size-small-state-default-theme-dark.png", modes: ["theme--dark"] } },
};

export const SizeSmallStateHover: Story = {
  args: { size: "Small", state: "Hover" },
  parameters: { fanta: { node: "n_00000000000000000000000008", golden: "atoms-button--size-small-state-hover.png" } },
};

export const SizeSmallStateHoverThemeDark: Story = {
  args: { size: "Small", state: "Hover" },
  parameters: { fanta: { node: "n_00000000000000000000000008", golden: "atoms-button--size-small-state-hover-theme-dark.png", modes: ["theme--dark"] } },
};

export const SizeLargeStateDefault: Story = {
  args: { size: "Large", state: "Default" },
  parameters: { fanta: { node: "n_0000000000000000000000000A", golden: "atoms-button--size-large-state-default.png" } },
};

export const SizeLargeStateDefaultThemeDark: Story = {
  args: { size: "Large", state: "Default" },
  parameters: { fanta: { node: "n_0000000000000000000000000A", golden: "atoms-button--size-large-state-default-theme-dark.png", modes: ["theme--dark"] } },
};

export const SizeLargeStateHover: Story = {
  args: { size: "Large", state: "Hover" },
  parameters: { fanta: { node: "n_0000000000000000000000000C", golden: "atoms-button--size-large-state-hover.png" } },
};

export const SizeLargeStateHoverThemeDark: Story = {
  args: { size: "Large", state: "Hover" },
  parameters: { fanta: { node: "n_0000000000000000000000000C", golden: "atoms-button--size-large-state-hover-theme-dark.png", modes: ["theme--dark"] } },
};
