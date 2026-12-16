import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { cn } from "../../../lib/cn";
import { Header } from "../../organisms/Header";

export type PageLayoutProps = Omit<ComponentPropsWithoutRef<"div">, "children" | "content"> & {
  content?: ReactNode;
};

export function PageLayout({
  content,
  className,
  ...props
}: PageLayoutProps) {
  return (
    <div
      data-fanta-id="n_0000000000000000000000000V"
      {...props}
      className={cn("flex flex-col items-stretch w-[390px] h-[600px] overflow-hidden", className)}
    >
      <Header
        data-fanta-id="n_0000000000000000000000000W"
        className="shrink-0 self-stretch w-auto"
      />
      <div
        data-fanta-id="n_0000000000000000000000000X"
        className="flex flex-col p-[24px] items-stretch flex-1 min-h-0 overflow-hidden"
      >
        {content ?? (
          <p
            data-fanta-id="n_0000000000000000000000000Y"
            className="shrink-0 h-fit font-['Inter'] text-[16px] font-normal leading-[1.5] text-[#111827]"
          >
            Page content
          </p>
        )}
      </div>
    </div>
  );
}
