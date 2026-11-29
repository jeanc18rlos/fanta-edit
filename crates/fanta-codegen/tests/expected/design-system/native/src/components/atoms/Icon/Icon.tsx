import type { ComponentPropsWithoutRef } from "react";
import { View } from "react-native";
import { cn } from "../../../lib/cn";
import { Path, Svg } from "../../../lib/svg";

export type IconProps = Omit<ComponentPropsWithoutRef<typeof View>, "children">;

export function Icon({
  className,
  ...props
}: IconProps) {
  return (
    <View
      testID="n_0000000000000000000000000E"
      {...props}
      className={cn("relative w-[24px] h-[24px] overflow-hidden", className)}
    >
      <Svg
        testID="n_0000000000000000000000000F"
        viewBox="0.49 0 19.02 18.09"
        fill="none"
        aria-hidden
        className="absolute left-[2.49px] top-[2px] w-[19.02px] h-[18.09px] text-theme-ink overflow-visible"
      >
        <Path
          d="M 10 0 L 12.938926261462367 5.954915028125263 L 19.510565162951536 6.9098300562505255 L 14.755282581475768 11.545084971874736 L 15.877852522924732 18.090169943749473 L 10 15 L 4.12214747707527 18.090169943749473 L 5.244717418524233 11.545084971874738 L 0.4894348370484636 6.909830056250527 L 7.061073738537633 5.954915028125264 Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      </Svg>
    </View>
  );
}
