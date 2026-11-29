import { cssInterop } from "nativewind";
import { Path, Svg } from "react-native-svg";

// NativeWind styles react-native-svg through its style prop; on a device the
// text color class becomes the color that `currentColor` fills read.
cssInterop(Svg, { className: { target: "style", nativeStyleToProp: { color: true } } });

export { Path, Svg };
