import { clsx, type ClassValue } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

// The theme's font sizes are `text-<token>` classes, which tailwind-merge
// would otherwise read as colors and drop beside a text color.
const twMerge = extendTailwindMerge({
  extend: { classGroups: { "font-size": [{ text: ["theme-body"] }] } },
});

export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
