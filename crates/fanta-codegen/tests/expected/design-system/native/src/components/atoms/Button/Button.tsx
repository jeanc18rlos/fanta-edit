import { cva } from "class-variance-authority";
import type { ComponentPropsWithoutRef } from "react";
import { Pressable, Text } from "react-native";
import { cn } from "../../../lib/cn";

const fantaMembers: Record<string, number | undefined> = {
  "Size=Small, State=Default": 0,
  "Size=Small, State=Hover": 1,
  "Size=Large, State=Default": 2,
  "Size=Large, State=Hover": 3,
};

const fantaIds = [
  ["n_00000000000000000000000006", "n_00000000000000000000000007"],
  ["n_00000000000000000000000008", "n_00000000000000000000000009"],
  ["n_0000000000000000000000000A", "n_0000000000000000000000000B"],
  ["n_0000000000000000000000000C", "n_0000000000000000000000000D"],
];

const rootStyles = cva("flex-row gap-x-[8px] justify-center items-center w-fit h-fit rounded-theme-radius overflow-hidden", {
  variants: {
    size: {
      Small: "px-[12px] py-[8px]",
      Large: "px-[16px] py-[12px]",
    },
    state: {
      Default: "bg-theme-primary hover:bg-[#1D4ED8]",
      Hover: "bg-[#1D4ED8]",
    },
  },
});

export type ButtonProps = Omit<ComponentPropsWithoutRef<typeof Pressable>, "children" | "size" | "state" | "label"> & {
  size?: "Small" | "Large";
  state?: "Default" | "Hover";
  label?: string;
};

export function Button({
  size = "Small",
  state = "Default",
  label = "Button",
  className,
  ...props
}: ButtonProps) {
  const member = fantaMembers["Size=" + size + ", State=" + state] ?? 0;
  const ids = fantaIds[member] ?? [];
  return (
    <Pressable
      role="button"
      testID={ids[0]}
      {...props}
      className={cn(rootStyles({ size, state }), className)}
    >
      <Text
        testID={ids[1]}
        className="shrink-0 w-fit h-fit font-theme-body text-theme-body text-theme-on-primary whitespace-nowrap"
      >
        {label}
      </Text>
    </Pressable>
  );
}
