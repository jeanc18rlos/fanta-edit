import { router } from "expo-router";
import type { ComponentPropsWithoutRef } from "react";
import { Text, View } from "react-native";
import { cn } from "../../../lib/cn";
import { Card } from "../../molecules/Card";

export type HeaderProps = Omit<ComponentPropsWithoutRef<typeof View>, "children">;

export function Header({
  className,
  ...props
}: HeaderProps) {
  return (
    <View
      testID="n_0000000000000000000000000Q"
      {...props}
      className={cn("flex-row px-[24px] py-[12px] justify-between items-center w-[390px] h-[64px] bg-theme-surface overflow-hidden", className)}
    >
      <Text
        testID="n_0000000000000000000000000R"
        className="shrink-0 w-fit h-fit font-['Inter'] text-[20px] font-bold leading-[1.5] text-theme-ink whitespace-nowrap"
      >
        Fanta
      </Text>
      <Text
        role="button"
        testID="n_0000000000000000000000000S"
        className="shrink-0 w-fit h-fit font-['Inter'] text-[16px] font-medium leading-[1.5] text-[#2563EB] whitespace-nowrap"
        onPress={() => router.push("/about")}
      >
        About
      </Text>
      <Card testID="n_0000000000000000000000000T" showGlyph={false} className="shrink-0" />
    </View>
  );
}
