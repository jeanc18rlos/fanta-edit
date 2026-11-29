import type { ComponentPropsWithoutRef } from "react";
import { View } from "react-native";
import { cn } from "../../../lib/cn";
import { Path, Svg } from "../../../lib/svg";

export type CheckProps = Omit<ComponentPropsWithoutRef<typeof View>, "children">;

export function Check({
  className,
  ...props
}: CheckProps) {
  return (
    <View
      testID="n_0000000000000000000000000G"
      {...props}
      className={cn("relative w-[24px] h-[24px] overflow-hidden", className)}
    >
      <Svg
        testID="n_0000000000000000000000000H"
        viewBox="4 6 16 12"
        fill="none"
        aria-hidden
        className="absolute left-[4px] top-[6px] w-[16px] h-[12px] text-[#16A34A] overflow-visible"
      >
        <Path d="M 4 12 L 10 18 L 20 6" stroke="currentColor" strokeWidth={2} />
      </Svg>
    </View>
  );
}
