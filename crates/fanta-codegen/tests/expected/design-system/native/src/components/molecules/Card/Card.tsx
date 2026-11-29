import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { Text, View } from "react-native";
import { cn } from "../../../lib/cn";
import { Button } from "../../atoms/Button";
import { Icon } from "../../atoms/Icon";

export type CardProps = Omit<ComponentPropsWithoutRef<typeof View>, "children" | "title" | "showGlyph" | "glyph"> & {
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
    <View
      testID="n_0000000000000000000000000J"
      {...props}
      className={cn("flex-col gap-y-[12px] p-[15px] items-start w-[300px] h-fit bg-theme-surface border-[1px] border-[#E5E7EB] rounded-[12px] shadow-[0px_4px_12px_0px_rgba(0,_0,_0,_0.122)] overflow-hidden", className)}
    >
      {showGlyph && (
        glyph ?? (
          <Icon testID="n_0000000000000000000000000K" className="shrink-0" />
        )
      )}
      <Text
        testID="n_0000000000000000000000000M"
        className="shrink-0 self-stretch h-fit font-['Inter'] text-[18px] font-bold leading-[1.5] text-theme-ink"
      >
        {title}
      </Text>
      <Text
        testID="n_0000000000000000000000000N"
        className="shrink-0 self-stretch h-fit font-['Inter'] text-[14px] font-normal leading-[1.5] text-[#4B5563]"
      >
        {"Supporting text & details."}
      </Text>
      <Button testID="n_0000000000000000000000000P" label="Open" className="shrink-0" />
    </View>
  );
}
