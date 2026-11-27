import { cva } from "class-variance-authority";
import type { ComponentPropsWithoutRef } from "react";
import { cn } from "../../../lib/cn";

const fantaIds: Record<string, readonly string[] | undefined> = {
  "Size=Small, State=Default": ["n_00000000000000000000000006", "n_00000000000000000000000007"],
  "Size=Small, State=Hover": ["n_00000000000000000000000008", "n_00000000000000000000000009"],
  "Size=Large, State=Default": ["n_0000000000000000000000000A", "n_0000000000000000000000000B"],
  "Size=Large, State=Hover": ["n_0000000000000000000000000C", "n_0000000000000000000000000D"],
};

const rootStyles = cva("flex gap-x-[8px] justify-center items-center w-fit h-fit rounded-theme-radius overflow-hidden", {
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

export type ButtonProps = Omit<ComponentPropsWithoutRef<"button">, "children" | "size" | "state" | "label"> & {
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
  const ids = fantaIds[`Size=${size}, State=${state}`] ?? fantaIds["Size=Small, State=Default"] ?? [];
  return (
    <button
      type="button"
      data-fanta-id={ids[0]}
      {...props}
      className={cn(rootStyles({ size, state }), className)}
    >
      <p
        data-fanta-id={ids[1]}
        className="shrink-0 w-fit h-fit font-theme-body text-theme-body text-theme-on-primary whitespace-nowrap"
      >
        {label}
      </p>
    </button>
  );
}
