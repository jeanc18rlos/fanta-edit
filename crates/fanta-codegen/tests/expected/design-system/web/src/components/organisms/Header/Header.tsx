import type { ComponentPropsWithoutRef } from "react";
import { navigate } from "../../../app/routes";
import { cn } from "../../../lib/cn";
import { Card } from "../../molecules/Card";

export type HeaderProps = Omit<ComponentPropsWithoutRef<"div">, "children">;

export function Header({
  className,
  ...props
}: HeaderProps) {
  return (
    <div
      data-fanta-id="n_0000000000000000000000000Q"
      {...props}
      className={cn("flex px-[24px] py-[12px] justify-between items-center w-[390px] h-[64px] bg-theme-surface overflow-hidden", className)}
    >
      <p
        data-fanta-id="n_0000000000000000000000000R"
        className="shrink-0 w-fit h-fit font-['Inter'] text-[20px] font-bold leading-[1.5] text-theme-ink whitespace-nowrap"
      >
        Fanta
      </p>
      <button
        type="button"
        data-fanta-id="n_0000000000000000000000000S"
        className="shrink-0 w-fit h-fit font-['Inter'] text-[16px] font-medium leading-[1.5] text-[#2563EB] whitespace-nowrap"
        onClick={() => navigate("/about")}
      >
        About
      </button>
      <Card data-fanta-id="n_0000000000000000000000000T" showGlyph={false} className="shrink-0" />
    </div>
  );
}
