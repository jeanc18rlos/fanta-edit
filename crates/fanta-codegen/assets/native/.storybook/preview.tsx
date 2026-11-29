import type { Preview } from "@storybook/react-native-web-vite";
import "../global.css";
// The font faces: Metro does not load the files a CSS url() names, so
// global.css leaves them to the theme's stylesheet.
import "../../theme/tokens.css";

// Every story file adds the golden-frame decorator, which draws the story in
// its golden's box and puts the story's mode classes on it.
const preview: Preview = {};

export default preview;
