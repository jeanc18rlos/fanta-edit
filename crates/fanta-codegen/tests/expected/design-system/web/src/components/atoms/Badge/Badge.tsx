import type { ComponentPropsWithoutRef } from "react";
import { cn } from "../../../lib/cn";

export type BadgeProps = Omit<ComponentPropsWithoutRef<"div">, "children" | "kind"> & {
  kind?: "Info" | "Warning";
};

export function Badge({
  kind = "Info",
  className,
  ...props
}: BadgeProps) {
  switch ("Kind=" + kind) {
    case "Kind=Warning":
      return (
        <div
          data-fanta-id="n_00000000000000000000000012"
          {...props}
          className={cn("flex gap-x-[4px] px-[10px] py-[4px] items-center w-fit h-fit bg-[#FEF3C7] rounded-[13px] overflow-hidden", className)}
        >
          <svg
            data-fanta-id="n_00000000000000000000000013"
            viewBox="0 0 8 8"
            fill="none"
            aria-hidden="true"
            className="shrink-0 w-[8px] h-[8px] text-[#B45309] overflow-visible"
          >
            <path
              d="M 0 4 C 0 1.7908610006768266 1.7908610006768266 0 4 0 C 6.209138999323173 0 8 1.7908610006768266 8 4 C 8 6.209138999323173 6.209138999323173 8 4 8 C 1.7908610006768266 8 0 6.209138999323173 0 4 Z"
              fill="currentColor"
            />
          </svg>
          <p
            data-fanta-id="n_00000000000000000000000014"
            className="shrink-0 w-fit h-fit font-['Inter'] text-[12px] font-semibold leading-[1.5] text-[#92400E] whitespace-nowrap"
          >
            Warning
          </p>
        </div>
      );
    default:
      return (
        <div
          data-fanta-id="n_00000000000000000000000010"
          {...props}
          className={cn("flex gap-x-[4px] px-[10px] py-[4px] items-center w-fit h-fit bg-[#DBEAFE] rounded-[13px] overflow-hidden", className)}
        >
          <p
            data-fanta-id="n_00000000000000000000000011"
            className="shrink-0 w-fit h-fit font-['Inter'] text-[12px] font-semibold leading-[1.5] text-[#1E40AF] whitespace-nowrap"
          >
            Info
          </p>
        </div>
      );
  }
}
