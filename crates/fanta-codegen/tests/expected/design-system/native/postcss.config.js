// Storybook's Vite build runs Tailwind over global.css; Metro does it through
// NativeWind (metro.config.js).
module.exports = {
  plugins: { tailwindcss: {} },
};
