import type { StorybookConfig } from "@storybook/react-native-web-vite";

// The React Native components rendered in a browser by react-native-web, with
// NativeWind turning their classes into CSS.
const config: StorybookConfig = {
  stories: ["../src/**/*.stories.tsx"],
  addons: ["@storybook/addon-a11y"],
  framework: {
    name: "@storybook/react-native-web-vite",
    options: {
      modulesToTranspile: ["nativewind", "react-native-css-interop"],
      pluginReactOptions: { jsxImportSource: "nativewind" },
    },
  },
  core: { disableTelemetry: true },
};

export default config;
