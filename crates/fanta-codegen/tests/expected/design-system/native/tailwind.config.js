const theme = require("../theme/tailwind.theme.cjs");

/** @type {import('tailwindcss').Config} */
module.exports = {
  ...theme,
  content: ["./app/**/*.{ts,tsx}", "./src/**/*.{ts,tsx}"],
  presets: [require("nativewind/preset")],
};
