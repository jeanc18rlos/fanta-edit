import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { Text, View } from "react-native";
import { cn } from "../../../lib/cn";
import { Header } from "../../organisms/Header";

export type PageLayoutProps = Omit<ComponentPropsWithoutRef<typeof View>, "children" | "content"> & {
  content?: ReactNode;
};

export function PageLayout({
  content,
  className,
  ...props
}: PageLayoutProps) {
  return (
    <View
      testID="n_0000000000000000000000000V"
      {...props}
      className={cn("flex-col items-stretch w-[390px] h-[600px] overflow-hidden", className)}
    >
      <Header testID="n_0000000000000000000000000W" className="shrink-0 self-stretch w-auto" />
      <View
        testID="n_0000000000000000000000000X"
        className="flex-col p-[24px] items-stretch flex-1 min-h-0 overflow-hidden"
      >
        {content ?? (
          <Text
            testID="n_0000000000000000000000000Y"
            className="shrink-0 h-fit font-['Inter'] text-[16px] font-normal leading-[1.5] text-[#111827]"
          >
            Page content
          </Text>
        )}
      </View>
    </View>
  );
}
