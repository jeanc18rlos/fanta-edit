import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { cn } from "../../../lib/cn";
import { Button } from "../../atoms/Button";
import { Icon } from "../../atoms/Icon";

export type CardProps = Omit<ComponentPropsWithoutRef<"div">, "children" | "title" | "showGlyph" | "glyph"> & {
  title?: string;
  showGlyph?: boolean;
  glyph?: ReactNode;
};

export function Card({
  title = "Card title",
  showGlyph = true,
  glyph,
  className,
  ...props
}: CardProps) {
  return (
    <div
      data-fanta-id="n_0000000000000000000000000J"
      {...props}
      className={cn("flex flex-col gap-y-[12px] p-[16px] items-start w-[300px] h-fit bg-theme-surface rounded-[12px] shadow-[inset_0_0_0_1px_#E5E7EB,_0px_4px_12px_0px_rgba(0,_0,_0,_0.122)] overflow-hidden", className)}
    >
      {showGlyph && (
        glyph ?? (
          <Icon data-fanta-id="n_0000000000000000000000000K" className="shrink-0" />
        )
      )}
      <p
        data-fanta-id="n_0000000000000000000000000M"
        className="shrink-0 self-stretch h-fit font-['Inter'] text-[18px] font-bold leading-[1.5] text-theme-ink"
      >
        {title}
      </p>
      <p
        data-fanta-id="n_0000000000000000000000000N"
        className="shrink-0 self-stretch h-fit font-['Inter'] text-[14px] font-normal leading-[1.5] text-[#4B5563]"
      >
        {"Supporting text & details."}
      </p>
      <Button data-fanta-id="n_0000000000000000000000000P" label="Open" className="shrink-0" />
    </div>
  );
}
